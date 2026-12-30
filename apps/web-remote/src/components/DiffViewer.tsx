import { tr } from "../i18n";
import { useState } from "react";
import { DiffLinesView } from "@crbyok/remote-ui";
export function DiffViewer({ diff }: { diff: string }) {
  const [open, set] = useState(false);
  const [page, show] = useState(0);
  if (!diff) return <small>{tr("没有可显示的差异")}</small>;
  if (diff.length < 32000) return <DiffLinesView diff={diff} maxHeight={360} />;
  if (!open)
    return <button onClick={() => set(true)}>{tr("分页查看长差异")}</button>;
  const count = Math.ceil(diff.length / 32000);
  return (
    <>
      <div className="actions">
        <button disabled={!page} onClick={() => show(page - 1)}>
          {tr("上一页")}
        </button>
        {page + 1} / {count}
        <button disabled={page + 1 === count} onClick={() => show(page + 1)}>
          {tr("下一页")}
        </button>
      </div>
      <pre>{diff.slice(page * 32000, (page + 1) * 32000)}</pre>
    </>
  );
}
