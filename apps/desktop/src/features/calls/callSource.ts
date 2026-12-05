import type { CallSummary, Model, PluginDescriptor } from "../../api/generated";
import { modelProviderName, providerDomain } from "../../shared/utils/modelProvider";

function parsePluginId(call: Pick<CallSummary, "model_hash" | "provider_url">): string | null {
  const hash = call.model_hash?.trim() ?? "";
  if (hash.startsWith("plugin:")) {
    const rest = hash.slice("plugin:".length);
    const id = rest.split("/")[0]?.trim();
    if (id) return id;
  }
  const url = call.provider_url?.trim() ?? "";
  if (url.startsWith("plugin://")) {
    const rest = url.slice("plugin://".length);
    const id = rest.split("/")[0]?.trim();
    if (id) return id;
  }
  return null;
}

/**
 * Resolves the human-readable model source label shown in Cursor's model picker
 * badge (e.g., plugin name, provider group name, or fallback host / Cursor Official).
 */
export function resolveCallSource(
  call: Pick<CallSummary, "call_kind" | "route" | "provider_type" | "model_hash" | "provider_url" | "request_url">,
  models: readonly Model[],
  plugins: readonly PluginDescriptor[],
): string {
  if (call.route === "cursor_official" || call.call_kind === "cursor_official") {
    return t("Cursor 官方");
  }

  if (call.route === "plugin" || call.provider_type === "plugin") {
    const pluginId = parsePluginId(call);
    if (pluginId) {
      const matched = plugins.find((plugin) => plugin.id === pluginId);
      const name = matched?.name?.trim();
      if (name) return name;
      return pluginId;
    }
    return t("插件");
  }

  const matchedModel = call.model_hash
    ? models.find((model) => model.id === call.model_hash)
    : undefined;
  if (matchedModel) {
    return modelProviderName(matchedModel);
  }

  const fallbackUrl = call.provider_url?.trim() || call.request_url?.trim() || "";
  if (fallbackUrl) {
    return providerDomain(fallbackUrl);
  }

  return "BYOK";
}
