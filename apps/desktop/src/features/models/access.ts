import { ALL_HARNESS_CLIENTS } from "../../shared/harnessClients";
import { record } from "../history/journal";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import type { HarnessClient, ProviderModel, ProviderModelUpdateInput } from "../../api/generated";
import { useApiScope } from "../../app/ApiScope";
import { controlApi } from "../../api/client";
import { topicKey } from "../../api/keys";
import { toggle } from "../../app/experience";
import { useState } from "react";
import { useMessage } from "../../ui/message";
import type { ModelRow } from "./catalog";
import { useUpdateProviderModel } from "../../api/providers";
import { useRefreshPlugin } from "../../api/plugins";
export function modelInput(m: ProviderModel): ProviderModelUpdateInput {
  const {
    display_name,
    image_generation,
    visible_clients,
    context_window_tokens,
    reasoning_effort,
    anthropic_max_tokens,
    anthropic_thinking_effort,
    max_completion_tokens,
    preset_context,
    preset_effort,
    preset_fast,
    thinking_budget_tokens,
    supported_reasoning_levels,
    tooltip_data,
  } = m;
  return {
    display_name,
    image_generation,
    visible_clients,
    context_window_tokens,
    reasoning_effort,
    anthropic_max_tokens,
    anthropic_thinking_effort,
    max_completion_tokens,
    preset_context,
    preset_effort,
    preset_fast,
    thinking_budget_tokens,
    supported_reasoning_levels,
    tooltip_data,
  };
}
export function useModelAccess(client: HarnessClient | undefined, revision: string) {
  const cache = useQueryClient(),
    scope = useApiScope(),
    key = [...topicKey(scope, "models"), "display"];
  const display = useQuery({ queryKey: key, queryFn: () => controlApi.modelDisplayGet(), enabled: !!client });
  const update = useUpdateProviderModel(),
    refresh = useRefreshPlugin(),
    message = useMessage(),
    [busy, setBusy] = useState(false);
  const shown = (row: ModelRow) =>
    display.data?.items.find((x) => x.model_id === row.id && x.client === client)?.shown;
  async function change(row: ModelRow, show?: boolean) {
    if (!client || busy) return;
    setBusy(true);
    try {
      if (show != null) {
        if (!display.data) throw Error(t("请刷新后重试"));
        const items = display.data.items.filter((x) => x.model_id !== row.id || x.client !== client);
        items.push({ client, model_id: row.id, shown: show });
        const result = await controlApi.modelDisplayUpdate({ ...display.data, items });
        cache.setQueryData(key, result);
        void record(row.name + " · " + t("显示"), {
          kind: "display",
          id: row.id,
          client,
          before: shown(row),
          after: show,
        });
      } else if (row.provider) {
        const m = row.provider.models.find((m) => m.id === row.id)!;
        await update.mutateAsync({
          providerId: row.provider.id,
          modelId: row.id,
          revision,
          input: {
            ...modelInput(m),
            visible_clients: toggle(m.visible_clients ?? [...ALL_HARNESS_CLIENTS], client),
          },
        });
        void record(row.name + " · " + t("使用"), {
          kind: "clients",
          provider: row.provider.id,
          id: row.id,
          before: m.visible_clients,
          after: toggle(m.visible_clients ?? [...ALL_HARNESS_CLIENTS], client),
        });
      } else if (row.plugin && row.channel) {
        const m = row.channel.models.find((x) => x.id === row.id)!;
        await controlApi.pluginsSetModelEnabled(row.plugin.id, row.channel.id, {
          modelId: m.modelId,
          enabled: m.enabled,
          visibleClients: toggle(m.configuredClients ?? m.visibleClients ?? [...ALL_HARNESS_CLIENTS], client),
        });
        void record(row.name + " · " + t("使用"), {
          kind: "clients",
          provider: row.channel.id,
          id: row.id,
          plugin: row.plugin.id,
          before: m.configuredClients ?? m.visibleClients,
          after: toggle(m.configuredClients ?? m.visibleClients ?? [...ALL_HARNESS_CLIENTS], client),
        });
        await refresh(row.plugin.id, { includeCatalog: true });
      }
      message(t("模型设置已保存"));
    } catch (e) {
      message(String(e));
      void display.refetch();
    } finally {
      setBusy(false);
    }
  }
  return { shown, change, busy, ready: !!display.data };
}
