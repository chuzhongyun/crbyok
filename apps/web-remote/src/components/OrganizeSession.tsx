import { useState } from "react";
import type { LinkSessionSummary, SessionView } from "@crbyok/remote-ui";
import type { Client } from "../connection/client";
import { tr } from "../i18n";
export function OrganizeSession({
  client,
  row,
  view,
  epoch,
}: {
  client: Client;
  row: LinkSessionSummary;
  view: SessionView;
  epoch: number;
}) {
  const [edit, set] = useState<{ previous: string; value: string }>();
  const [busy, wait] = useState(false);
  const [error, report] = useState(false);
  const active =
    row.state !== "idle" ||
    view.state !== "idle" ||
    !!row.tasks?.length ||
    !!row.pending_approvals ||
    !!view.active_turn_id ||
    !!view.queued_turns?.length ||
    !!view.pending_interactions.length;
  async function submit(change: "title" | "pinned" | "archived") {
    if (
      busy ||
      (row.archived && change !== "archived") ||
      document.hidden ||
      !view.hydrated ||
      view.session_id !== row.session_id
    )
      return;
    if (change === "archived" && !row.archived && active) return;
    const previous = change === "title" ? edit?.previous : !!row[change];
    const value = change === "title" ? edit?.value.trim() : !previous;
    if (change === "title" && (!value || previous !== row.title))
      return report(true);
    wait(true);
    report(false);
    try {
      await client.request("organize", {
        session: row.session_id,
        serial: view.serial,
        epoch,
        change,
        previous,
        value,
      });
      if (change === "title") set(undefined);
    } catch {
      report(true);
    } finally {
      wait(false);
    }
  }
  return (
    <details className="organize">
      <summary>{tr("整理会话")}</summary>
      <div className="actions">
        {!row.archived && (
          <>
            {edit ? (
              <form
                onSubmit={(e) => {
                  e.preventDefault();
                  void submit("title");
                }}
              >
                <input
                  aria-label={tr("会话标题")}
                  autoFocus
                  maxLength={120}
                  value={edit.value}
                  onChange={(e) => set({ ...edit, value: e.target.value })}
                />
                <div className="actions">
                  <button disabled={busy || !edit.value.trim()}>
                    {tr("保存标题")}
                  </button>
                  <button
                    type="button"
                    onClick={() => {
                      set(undefined);
                      report(false);
                    }}
                  >
                    {tr("取消")}
                  </button>
                </div>
              </form>
            ) : (
              <button
                disabled={busy}
                onClick={() => set({ previous: row.title, value: row.title })}
              >
                {tr("重命名")}
              </button>
            )}
            <button disabled={busy} onClick={() => submit("pinned")}>
              {row.pinned ? tr("取消置顶") : tr("置顶")}
            </button>
          </>
        )}
        <button
          disabled={busy || (!row.archived && active)}
          onClick={() => submit("archived")}
        >
          {row.archived ? tr("恢复会话") : tr("归档")}
        </button>
      </div>
      {error && (
        <p role="alert">{tr("会话已变化或未确认，请核对电脑后重试。")}</p>
      )}
    </details>
  );
}
