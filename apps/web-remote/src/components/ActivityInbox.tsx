import { tr } from "../i18n";
import type { LinkSessionSummary as Row } from "@crbyok/remote-ui";
import { activity } from "../session/activity";
export function ActivityInbox({
  rows,
  unread,
  pick,
}: {
  rows: Row[];
  unread: Set<string>;
  pick: (id: string) => void;
}) {
  const waiting = rows.filter((r) => !r.archived && activity(r) === "pending");
  const alerts = rows.filter(
    (r) => !r.archived && unread.has(r.session_id) && activity(r) !== "pending",
  );
  const events = [...waiting, ...alerts];
  if (!events.length) return null;
  return (
    <details className="inbox">
      <summary aria-live="polite">
        {tr("待我处理")} {waiting.length} · {tr("未读")} {unread.size}
      </summary>
      <nav>
        {events.map((r) => (
          <button key={r.session_id} onClick={() => pick(r.session_id)}>
            <small>
              {activity(r) === "pending"
                ? tr("有待处理事项")
                : r.last_outcome === "failed"
                  ? tr("失败")
                  : r.last_outcome === "interrupted"
                    ? tr("已中断")
                    : tr("完成")}
            </small>
            <strong>{r.title || tr("未命名会话")}</strong>
            <small>
              {tr("项目")} · {r.workspace_path ?? r.workspace_paths?.[0]}
            </small>
          </button>
        ))}
      </nav>
    </details>
  );
}
