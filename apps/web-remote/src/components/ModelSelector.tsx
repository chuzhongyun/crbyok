import { useRef } from "react";
import { useLayout } from "../layout/Viewport";
import { tr } from "../i18n";
import {
  resolveModel,
  formatParamChip,
  type LinkModelOption,
  type LinkSessionSummary,
} from "@crbyok/remote-ui";
import type { Draft } from "../session/drafts";
export function ModelSelector({
  models,
  row,
  draft,
  update,
}: {
  models: LinkModelOption[];
  row: LinkSessionSummary | null;
  draft: Draft;
  update: (p: Partial<Draft>) => void;
}) {
  const available = models.filter(
    (m) => !m.clients.length || m.clients.includes("cursor"),
  );
  const { activeModel, selected, options } = resolveModel(
    available,
    "cursor",
    row,
    draft.model,
    draft.params,
  );
  const label =
    activeModel && !draft.model
      ? [activeModel.label, formatParamChip(options, activeModel)]
          .filter(Boolean)
          .join(" · ")
      : "";
  const groups = [...new Set(available.map((m) => m.group))];
  const compact = useLayout() === "phone";
  const panel = useRef<HTMLDialogElement>(null);
  const params = (
    <>
      {" "}
      {selected &&
        (["context", "effort"] as const).map((field) => {
          const choices =
            field === "context"
              ? selected.context_options
              : selected.effort_options;
          const name = field === "context" ? tr("上下文") : tr("思考强度");
          return choices?.length ? (
            <label key={field}>
              {name}{" "}
              <select
                aria-label={name}
                value={(draft.params[field] && options[field]) || ""}
                onChange={(e) => {
                  const next = { ...draft.params };
                  if (e.target.value) next[field] = e.target.value;
                  else delete next[field];
                  update({ params: next });
                }}
              >
                <option value="">{tr("默认")}</option>
                {choices.map((c) => (
                  <option key={c.value} value={c.value}>
                    {c.label}
                  </option>
                ))}
              </select>
            </label>
          ) : null;
        })}
      {selected?.supports_fast && (
        <label>
          <input
            type="checkbox"
            checked={
              options.fast ??
              (row?.model_id === selected.id && !!row.model_params?.fast)
            }
            onChange={(e) =>
              update({ params: { ...draft.params, fast: e.target.checked } })
            }
          />{" "}
          Fast{options.fast == null ? " · " + tr("默认") : ""}
        </label>
      )}
      {selected?.supports_fast && options.fast != null && (
        <button
          type="button"
          onClick={() => {
            const next = { ...draft.params };
            delete next.fast;
            update({ params: next });
          }}
        >
          {tr("恢复默认速度")}
        </button>
      )}
    </>
  );
  return (
    <>
      {selected && <small>{tr("本次发送")}</small>}
      <select
        aria-label={tr("模型")}
        value={draft.model}
        onChange={(e) => update({ model: e.target.value, params: {} })}
      >
        <option value="">
          {tr("沿用 Cursor")}
          {label ? " · " + label : ""}
        </option>
        {draft.model && !selected && (
          <option disabled value={draft.model}>
            {tr("模型已不可用")}
          </option>
        )}
        {groups.map((group) => (
          <optgroup key={group} label={group || tr("其他")}>
            {available
              .filter((m) => m.group === group)
              .map((m) => (
                <option key={m.id} value={m.id}>
                  {m.label}
                </option>
              ))}
          </optgroup>
        ))}
      </select>
      {selected &&
      (selected.supports_fast ||
        selected.context_options?.length ||
        selected.effort_options?.length) ? (
        compact ? (
          <>
            <button
              type="button"
              onClick={() => panel.current?.showModal()}
              aria-haspopup="dialog"
            >
              {tr("参数")}
            </button>
            <dialog
              ref={panel}
              className="model-options"
              aria-label={tr("模型参数")}
            >
              <h2>{tr("模型参数")}</h2>
              {params}
              <button
                className="primary"
                type="button"
                onClick={() => panel.current?.close()}
              >
                {tr("完成")}
              </button>
            </dialog>
          </>
        ) : (
          params
        )
      ) : null}
    </>
  );
}
