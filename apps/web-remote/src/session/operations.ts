import { belongs } from "./target";
import { tr } from "../i18n";
import {
  resolveModel,
  type LinkModelOption,
  type LinkSessionSummary,
  type SessionView,
} from "@crbyok/remote-ui";
import type { Draft } from "./drafts";

export function modeOf(view?: SessionView) {
  return (
    (["agent", "ask", "plan", "debug"] as const).find(
      (m) => m === view?.mode,
    ) ?? "agent"
  );
}
export function sendParams(
  draft: Draft,
  models: LinkModelOption[],
  workspace: string,
  epoch: number,
  session: LinkSessionSummary | null,
  view?: SessionView,
) {
  if (
    !draft.operation ||
    (!draft.text.trim() &&
      !draft.images?.length &&
      !draft.references?.length) ||
    !workspace ||
    epoch <= 0
  )
    throw new Error(tr("发送参数不完整"));
  if (session && (!view?.hydrated || session.session_id !== view.session_id))
    throw new Error(tr("请等待会话同步"));
  if (
    (session && (session.archived || !belongs(session, workspace))) ||
    draft.references?.some((ref) => ref.workspace !== workspace)
  )
    throw new Error(tr("目标项目或会话已变化，请重新选择"));
  const { selected, options } = resolveModel(
    models,
    "cursor",
    session,
    draft.model,
    draft.params,
  );
  if (draft.model && !selected) throw new Error(tr("模型不可用，请重新选择"));
  if (
    selected &&
    (["context", "effort"] as const).some(
      (key) =>
        selected[key === "context" ? "context_options" : "effort_options"]
          ?.length &&
        draft.params[key] != null &&
        draft.params[key] !== options[key],
    )
  )
    throw new Error(tr("模型选项已变化，请重新选择"));
  if (!draft.mode && view?.mode && view.mode !== modeOf(view))
    throw new Error(tr("当前模式不支持，请选择发送模式"));
  return {
    client: "cursor",
    images: draft.images,
    references: draft.references,
    workspace,
    epoch,
    operation: draft.operation,
    text: draft.text.trim(),
    session: session?.session_id ?? null,
    serial: view?.serial,
    mode: draft.mode ?? modeOf(view),
    model: selected?.id,
    model_params: selected && Object.keys(options).length ? options : undefined,
  };
}
