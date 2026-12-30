import type { LinkModelOption, LinkModelParams, LinkSessionSummary } from "./types";

export function resolveModel(
  models: LinkModelOption[], client: string, session: Pick<LinkSessionSummary, "model_id" | "model_params"> | null,
  model: string, draftParams: LinkModelParams,
) {
  const activeModel = models.find(
    (m) => m.id === (model || session?.model_id) && (!m.clients.length || m.clients.includes(client)),
  );
  const selected = model ? activeModel : undefined;
  // Inherited parameters describe Cursor's last selection. Only edits override a send.
  const params = selected
    ? { context: selected.default_context, effort: selected.default_effort, ...draftParams }
    : session?.model_params ?? {};
  const options: LinkModelParams = {};
  if (activeModel?.context_options?.some((o) => o.value === params.context))
    options.context = params.context;
  if (activeModel?.effort_options?.some((o) => o.value === params.effort)) options.effort = params.effort;
  if (activeModel?.supports_fast && params.fast != null) options.fast = params.fast;
  return { activeModel, selected, options };
}

export function formatParamChip(params: LinkModelParams, model: LinkModelOption | null): string {
  if (!model) return "";
  return [
    model.context_options?.find((o) => o.value === params.context)?.label,
    model.effort_options?.find((o) => o.value === params.effort)?.label,
    model.supports_fast && params.fast && "Fast",
  ]
    .filter(Boolean)
    .join(" · ");
}
