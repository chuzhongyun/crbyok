import { tr } from "../i18n";
import type { Grant } from "../connection/protocol";
export function PermissionSummary({ grant }: { grant: Grant }) {
  return (
    <p className="permissions">
      {[
        tr("查看"),
        grant.messages && tr("发送消息"),
        grant.approvals && tr("审批"),
        grant.review && tr("文件审阅"),
      ]
        .filter(Boolean)
        .join(" · ")}
      {" · "}
      {grant.roots.length}
      {tr("个工作区")}
    </p>
  );
}
