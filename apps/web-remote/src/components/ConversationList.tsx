import { useState } from "react";
import { tr } from "../i18n";
import type { LinkSessionSummary } from "@crbyok/remote-ui";
import { SessionStatus } from "./SessionStatus";
export function ConversationList({
  rows,
  global,
  unread,
  sid,
  pick,
}: {
  rows: LinkSessionSummary[];
  global: boolean;
  unread: Set<string>;
  sid: string | null;
  pick: (id: string) => void;
}) {
  const [limit, more] = useState(80);
  const counts = new Map<string, number>();
  for (const row of rows)
    counts.set(row.title ?? "", 1 + (counts.get(row.title ?? "") ?? 0));
  return (
    <nav aria-label={tr("最近活动")}>
      {rows.slice(0, limit).map((r) => (
        <button
          key={r.session_id}
          aria-current={r.session_id === sid}
          onClick={() => pick(r.session_id)}
        >
          <strong>
            {unread.has(r.session_id) && (
              <span className="unread" aria-label={tr("未读")}>
                ●{" "}
              </span>
            )}
            {r.pinned && <span className="pin">{tr("置顶")} · </span>}
            {r.title || tr("未命名会话")}
          </strong>
          {global && (
            <small>{r.workspace_path ?? r.workspace_paths?.[0]}</small>
          )}
          {(counts.get(r.title ?? "") ?? 0) > 1 && (
            <small>{r.session_id}</small>
          )}
          {r.preview && (
            <small>
              {r.preview.replace(/\x60{3}.*$/g, "…").replace(/\*\*/g, "")}
            </small>
          )}
          <div>
            <SessionStatus row={r} />{" "}
            {r.updated_at_ms > 0 && (
              <small>{new Date(r.updated_at_ms).toLocaleString()}</small>
            )}
          </div>
        </button>
      ))}
      {rows.length > limit && (
        <button onClick={() => more(limit + 80)}>{tr("下一页")}</button>
      )}
      {!rows.length && <small>{tr("没有匹配的会话")}</small>}
    </nav>
  );
}
