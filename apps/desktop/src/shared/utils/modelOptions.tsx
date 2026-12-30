import type { HarnessClient, OverviewObservedModel, PluginDescriptor, PluginModelDescriptor } from "../../api/generated";
import type { Model } from "../../api/models";
import { pluginText } from "../../api/plugins";
import { Icon } from "../../ui/Icon";
import { type ModelSelectOption } from "../../ui/ModelSelect";
import { ProviderIcon } from "../../ui/ProviderIcon";
import { claudeIcon, flatColorOrganizationIcon, geminiIcon, openAiIcon } from "../../ui/icons";
import { isPluginEnabled, modelProviderName, providerDomain } from "./modelProvider";

function parseObservedPluginId(observed: Pick<OverviewObservedModel, "model_hash" | "provider_url">): string | null {
  const hash = observed.model_hash?.trim() ?? "";
  if (hash.startsWith("plugin:")) {
    const id = hash.slice("plugin:".length).split("/")[0]?.trim();
    if (id) return id;
  }
  const url = observed.provider_url?.trim() ?? "";
  if (url.startsWith("plugin://")) {
    const id = url.slice("plugin://".length).split("/")[0]?.trim();
    if (id) return id;
  }
  return null;
}

function modelTypeIcon(type: string) {
  return type === "anthropic" ? claudeIcon : type === "gemini" ? geminiIcon : openAiIcon;
}

function pluginGroupIcon(icon: string) {
  return icon ? <Icon src={icon} size="1em" /> : <Icon icon={flatColorOrganizationIcon} size="1em" />;
}

export function buildModelSelectOptions({
  models,
  plugins,
  pluginImages = [],
  locale,
  client,
  leading = [],
  includeDisabledPlugins = false,
  includeModelIdInLabel = false,
  observedModels = [],
  onlyObserved = false,
  fallbackValue,
  fallbackGroup = "CR BYOK",
}: {
  models: readonly Model[];
  plugins: readonly PluginDescriptor[];
  pluginImages?: readonly PluginModelDescriptor[];
  locale: string;
  client?: HarnessClient;
  leading?: ModelSelectOption[];
  includeDisabledPlugins?: boolean;
  includeModelIdInLabel?: boolean;
  observedModels?: readonly OverviewObservedModel[];
  onlyObserved?: boolean;
  fallbackValue?: string;
  fallbackGroup?: string;
}): ModelSelectOption[] {
  const options: ModelSelectOption[] = [...leading];
  const seen = new Set<string>(leading.map((item) => item.value));
  const observedHashes = new Set(observedModels.map((item) => item.model_hash));

  for (const model of models) {
    if (onlyObserved && !observedHashes.has(model.id)) continue;
    if (
      client
      && !onlyObserved
      && model.visible_clients !== undefined
      && !model.visible_clients.includes(client)
    ) {
      continue;
    }
    seen.add(model.id);
    const group = modelProviderName(model);
    options.push({
      value: model.id,
      label: includeModelIdInLabel && model.display_name && model.display_name !== model.model_id
        ? `${model.display_name}（${model.model_id}）`
        : model.display_name || model.model_id,
      group,
      groupIcon: <ProviderIcon icon={model.provider_icon} baseUrl={model.base_url} name={group} size="sm" />,
      icon: modelTypeIcon(model.type),
    });
  }

  for (const model of pluginImages) {
    seen.add(model.id);
    options.push({
      value: model.id,
      label: includeModelIdInLabel && model.displayName !== model.modelId
        ? `${model.displayName}（${model.modelId}）` : model.displayName,
      group: model.pluginName,
      groupIcon: pluginGroupIcon(model.icon),
    });
  }

  for (const plugin of plugins) {
    const groupIcon = pluginGroupIcon(plugin.icon);
    const pluginEnabled = isPluginEnabled(plugin);
    const pluginMatchesClient =
      !client
      || plugin.enabledClients === undefined
      || plugin.enabledClients.includes(client);
    const customGroup = plugin.customName?.trim();
    for (const provider of plugin.providers) {
      const group = customGroup || pluginText(provider.displayName, locale) || plugin.name;
      for (const model of provider.models) {
        if (model.imageGeneration && !onlyObserved) continue;
        if (onlyObserved) {
          if (!observedHashes.has(model.id)) continue;
        } else {
          const active = pluginEnabled && pluginMatchesClient && (!client||!model.visibleClients||model.visibleClients.includes(client)) && provider.configured && model.enabled;
          if (!active && !includeDisabledPlugins && !observedHashes.has(model.id)) continue;
        }
        seen.add(model.id);
        options.push({
          value: model.id,
          label: model.displayName,
          group,
          groupIcon,
          iconSrc: model.icon || undefined,
          icon: model.icon ? undefined : flatColorOrganizationIcon,
        });
      }
    }
  }

  for (const observed of observedModels) {
    if (!observed.model_hash || seen.has(observed.model_hash)) continue;
    seen.add(observed.model_hash);
    if (observed.provider_type === "cursor-official" || observed.provider_type === "cursor_official") {
      options.push({
        value: observed.model_hash,
        label: observed.display_name || observed.model_id,
        group: t("Cursor 官方"),
      });
      continue;
    }
    if (observed.test_only) continue;
    const pluginId = parseObservedPluginId(observed);
    const isPlugin = observed.provider_type === "plugin" || pluginId !== null;
    if (isPlugin) {
      options.push({
        value: observed.model_hash,
        label: observed.display_name || observed.model_id,
        group: pluginId ? t("{source}（已移除）", { source: pluginId }) : t("历史插件模型"),
        groupIcon: <Icon icon={flatColorOrganizationIcon} size="1em" />,
        icon: flatColorOrganizationIcon,
      });
      continue;
    }
    const host = observed.provider_url?.trim() ? providerDomain(observed.provider_url) : "";
    options.push({
      value: observed.model_hash,
      label: observed.display_name || observed.model_id,
      group: host ? t("{source}（已移除）", { source: host }) : t("历史模型"),
      groupIcon: host ? <ProviderIcon baseUrl={observed.provider_url} name={host} size="sm" /> : undefined,
      icon: modelTypeIcon(observed.provider_type),
    });
  }

  if (fallbackValue && !seen.has(fallbackValue)) {
    options.push({ value: fallbackValue, label: fallbackValue, group: fallbackGroup });
  }

  return options;
}
