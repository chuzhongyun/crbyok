import type { OverviewObservedModel, PluginDescriptor } from "../../api/generated";
import type { Model } from "../../api/models";
import { pluginText } from "../../api/plugins";
import { Icon } from "../../ui/Icon";
import { type ModelSelectOption } from "../../ui/ModelSelect";
import { ProviderIcon } from "../../ui/ProviderIcon";
import { claudeIcon, flatColorOrganizationIcon, geminiIcon, openAiIcon } from "../../ui/icons";
import { modelProviderName } from "./modelProvider";

function modelTypeIcon(type: string) {
  return type === "anthropic" ? claudeIcon : type === "gemini" ? geminiIcon : openAiIcon;
}

function pluginGroupIcon(icon: string) {
  return icon ? <Icon src={icon} size="1em" /> : <Icon icon={flatColorOrganizationIcon} size="1em" />;
}

export function buildModelSelectOptions({
  models,
  plugins,
  locale,
  leading = [],
  includeDisabledPlugins = false,
  includeModelIdInLabel = false,
  observedModels = [],
  fallbackValue,
}: {
  models: readonly Model[];
  plugins: readonly PluginDescriptor[];
  locale: string;
  leading?: ModelSelectOption[];
  includeDisabledPlugins?: boolean;
  includeModelIdInLabel?: boolean;
  observedModels?: readonly OverviewObservedModel[];
  fallbackValue?: string;
}): ModelSelectOption[] {
  const options: ModelSelectOption[] = [...leading];
  const seen = new Set<string>(leading.map((item) => item.value));
  const observedHashes = new Set(observedModels.map((item) => item.model_hash));

  for (const model of models) {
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

  for (const plugin of plugins) {
    const groupIcon = pluginGroupIcon(plugin.icon);
    for (const provider of plugin.providers) {
      const group = pluginText(provider.displayName, locale) || plugin.name;
      for (const model of provider.models) {
        const active = provider.configured && model.enabled;
        if (!active && !includeDisabledPlugins && !observedHashes.has(model.id)) continue;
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
    const isPlugin = observed.provider_type === "plugin";
    options.push({
      value: observed.model_hash,
      label: observed.display_name || observed.model_id,
      group: isPlugin ? t("历史插件模型") : t("历史模型"),
      groupIcon: isPlugin ? <Icon icon={flatColorOrganizationIcon} size="1em" /> : undefined,
      icon: isPlugin ? flatColorOrganizationIcon : modelTypeIcon(observed.provider_type),
    });
  }

  if (fallbackValue && !seen.has(fallbackValue)) {
    options.push({ value: fallbackValue, label: fallbackValue, group: "Cursor" });
  }

  return options;
}
