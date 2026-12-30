import type {
  LinkSessionSummary,
  LinkModelParams,
  LinkModelOption,
} from "@crbyok/remote-ui";
import { tr } from "../i18n";

export type Selection = { model: string; params: LinkModelParams };
export function ModelReadback({
  row,
  last,
  models,
}: {
  row: LinkSessionSummary | null;
  last?: Selection;
  models: LinkModelOption[];
}) {
  if (!row) return null;
  const current = row.model_params;
  const label = (id: string) => models.find((m) => m.id === id)?.label ?? id;
  const values = (p?: LinkModelParams | null) =>
    [
      p?.context,
      p?.effort,
      p?.fast == null ? undefined : p.fast ? "Fast ✓" : "Fast ×",
    ]
      .filter(Boolean)
      .join(" · ");
  const fields = (["context", "effort", "fast"] as const).filter(
    (k) => last?.params[k] != null,
  );
  const missing = !row.model_id || fields.some((k) => current?.[k] == null);
  const differs =
    last &&
    ((row.model_id && row.model_id !== last.model) ||
      fields.some(
        (k) => current?.[k] != null && current[k] !== last.params[k],
      ));
  return (
    <details className="readback" open={!!last}>
      <summary>
        {tr("Cursor 当前值")} ·{" "}
        {row.model_id ? label(row.model_id) : tr("Cursor 未返回该项")}
      </summary>
      <p>{values(current) || tr("Cursor 未返回该项")}</p>
      {last && (
        <p>
          {tr("上次发送")} · {label(last.model)} · {values(last.params)}
          {differs && <strong> · {tr("会话回读与发送选项不同")}</strong>}
          {missing && <> · {tr("Cursor 未返回该项")}</>}
        </p>
      )}
    </details>
  );
}
