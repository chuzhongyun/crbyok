import type { IconifyIcon } from "@iconify/react/offline";
import cursorIconUrl from "../../design/assets/icons/cursor.svg";
import type { CallSummary, Model, PluginDescriptor } from "../../api/generated";
import { formatCursorDisplayName, preferences } from "../../app/preferences";
import { modelProviderName, providerDomain } from "../../shared/utils/modelProvider";
import { claudeIcon, openAiIcon } from "../../ui/icons";

export type CallClientKind = "cursor" | "claude_code" | "claude_desktop" | "codex" | "external_api" | "model_test";

export type CallClientInfo = {
  kind: CallClientKind;
  label: string;
  icon?: IconifyIcon | string;
};

export function callModelLabel(call: Pick<CallSummary, "routing" | "display_name" | "model_id">): string {
  const model = call.display_name || call.model_id;
  return call.routing ? `${call.routing.group_name} → ${model}` : model;
}

/**
 * Resolves which client/caller originated a recorded call from its `call_id` prefix
 * and route metadata (`Cursor` / `Grok Build`, `Claude Code`, `Codex`, `外部 API`, `模型测试`).
 */
export function resolveCallClient(
  call: Pick<CallSummary, "call_id" | "call_kind" | "route">,
): CallClientInfo {
  const id = call.call_id?.trim() ?? "";
  if (id.startsWith("harness:codex:")) {
    return { kind: "codex", label: "Codex", icon: openAiIcon };
  }
  if (id.startsWith("harness:claude-code:")) {
    return { kind: "claude_code", label: "Claude Code", icon: claudeIcon };
  }
  if (id.startsWith("harness:claude-desktop:")) {
    return { kind: "claude_desktop", label: "Claude Desktop", icon: claudeIcon };
  }
  if (id.startsWith("external-api:")) {
    return { kind: "external_api", label: t("外部 API") };
  }
  if (id.startsWith("model-test-")) {
    return { kind: "model_test", label: t("模型测试") };
  }
  return {
    kind: "cursor",
    label: formatCursorDisplayName(preferences.getSnapshot().cursorDisplayNameMode),
    icon: cursorIconUrl,
  };
}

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
