import { tr } from "../i18n";
import type { LinkSessionSummary, SessionView } from "@crbyok/remote-ui";
export function SessionStatus({
  row,
  view,
}: {
  row: LinkSessionSummary;
  view?: SessionView;
}) {
  const state = view?.state ?? row.state;
  const label =
    state === "running"
      ? tr("运行中")
      : state === "awaiting_input"
        ? tr("等待回复")
        : row.last_outcome === "failed"
          ? tr("失败")
          : row.last_outcome === "interrupted"
            ? tr("已中断")
            : row.last_outcome === "completed"
              ? tr("完成")
              : tr("空闲");
  return (
    <small>
      {label}
      {row.pending_approvals > 0 && tr(" · 待审批 ") + row.pending_approvals}
    </small>
  );
}
