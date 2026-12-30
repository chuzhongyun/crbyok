import { tr } from "../i18n";
import type { Client } from "../connection/client";
import { SkillPicker } from "./SkillPicker";
import { ImageAttachment } from "./ImageAttachment";
import type {
  AgentMode,
  LinkModelOption,
  LinkSessionSummary,
  SessionView,
} from "@crbyok/remote-ui";
import { ModelSelector } from "./ModelSelector";
import type { Draft } from "../session/drafts";
import { modeOf } from "../session/operations";
export function MessageComposer({
  draft,
  client,
  reading,
  update,
  models,
  row,
  view,
  disabled,
  send,
  stop,
}: {
  draft: Draft;
  client: Client;
  reading: (v: boolean) => void;
  update: (p: Partial<Draft>) => void;
  models: LinkModelOption[];
  row: LinkSessionSummary | null;
  view?: SessionView;
  disabled: boolean;
  send: () => void;
  stop: () => void;
}) {
  const chosen = models.find(
    (m) =>
      m.id === draft.model &&
      (!m.clients.length || m.clients.includes("cursor")),
  );
  const unavailable =
    !!draft.model &&
    (!chosen ||
      (draft.params.context != null &&
        !chosen.context_options?.some(
          (c) => c.value === draft.params.context,
        )) ||
      (draft.params.effort != null &&
        !chosen.effort_options?.some((c) => c.value === draft.params.effort)) ||
      (draft.params.fast != null && !chosen.supports_fast));
  const unsupported = !!view?.mode && view.mode !== modeOf(view);
  const canSend =
    !disabled &&
    !draft.operation &&
    !unavailable &&
    (!unsupported || !!draft.mode) &&
    !!(draft.text.trim() || draft.images?.length || draft.references?.length);
  return (
    <form
      className="composer"
      onSubmit={(e) => {
        e.preventDefault();
        if (canSend) send();
      }}
    >
      <textarea
        rows={3}
        aria-label={tr("消息")}
        placeholder={tr("发消息…  ⌘ / Ctrl + Enter 发送")}
        value={draft.text}
        disabled={!!draft.operation}
        onChange={(e) => update({ text: e.target.value })}
        onKeyDown={(e) => {
          if (
            !e.nativeEvent.isComposing &&
            e.key === "Enter" &&
            (e.ctrlKey || e.metaKey)
          ) {
            e.preventDefault();
            if (canSend) send();
          }
        }}
      />
      <fieldset disabled={disabled || !!draft.operation}>
        <div className="tools">
          <ImageAttachment
            images={draft.images ?? []}
            update={(images) => update({ images })}
            disabled={disabled || !!draft.operation}
            busy={reading}
          />
          <SkillPicker
            client={client}
            pick={(name) => update({ text: "/" + name + " " + draft.text })}
          />
          {draft.references?.map((r, i) => (
            <button
              type="button"
              key={r.path}
              onClick={() =>
                update({
                  references: draft.references?.filter((_, n) => i !== n),
                })
              }
            >
              {r.path} ×
            </button>
          ))}
        </div>
        <div className="send-options">
          <select
            aria-label={tr("模式")}
            value={draft.mode ?? ""}
            onChange={(e) =>
              update({
                mode: (e.target.value || undefined) as AgentMode | undefined,
              })
            }
          >
            <option value="" disabled={unsupported}>
              {unsupported
                ? tr("当前模式不支持，请选择发送模式")
                : tr("沿用模式") + " · " + modeOf(view)}
            </option>
            {["Agent", "Ask", "Plan", "Debug"].map((m) => (
              <option key={m} value={m.toLowerCase()}>
                {m}
              </option>
            ))}
          </select>
          <ModelSelector
            models={models}
            row={row}
            draft={draft}
            update={update}
          />
        </div>
        {unavailable && (
          <span role="alert">
            {tr("模型选项已变化，请重新选择")}{" "}
            <button
              type="button"
              onClick={() => update({ model: "", params: {} })}
            >
              {tr("沿用 Cursor")}
            </button>
          </span>
        )}
        {view?.active_turn_id && (
          <button type="button" onClick={stop}>
            {tr("停止")}
          </button>
        )}
        <button className="primary" disabled={!canSend} type="submit">
          {view?.state === "running" ? tr("排队发送") : tr("发送")}
        </button>
      </fieldset>
    </form>
  );
}
