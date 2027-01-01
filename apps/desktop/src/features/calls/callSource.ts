import type { IconifyIcon } from "@iconify/react/offline";
import cursorIconUrl from "../../design/assets/icons/cursor.svg";
import type { CallSummary, Model, PluginDescriptor } from "../../api/generated";
import { formatCursorDisplayName, preferences } from "../../app/preferences";
import { modelProviderName, providerDomain } from "../../shared/utils/modelProvider";
import { claudeIcon, openAiIcon } from "../../ui/icons";

export type CallClientKind = "cursor" | "claude_code" | "claude_desktop" | "codex" | "external_api" | "model_test" | "acp_panel";

export type CallClientInfo = {
  kind: CallClientKind;
  label: string;
  icon?: IconifyIcon | string;
};

export function callModelLabel(call: Pick<CallSummary, "routing" | "display_name" | "model_id">): string {
  const model = call.display_name || call.model_id;
  return call.routing ? `${call.routing.group_name} → ${model}` : model;
}

export function callKindLabel(call: Pick<CallSummary, "call_id" | "call_kind">): string {
  if (/^acp:(panel|cursor|delegate):codex:/.test(call.call_id)) return call.call_id.startsWith("acp:delegate:") ? "App Server · Task" : "App Server";
  if (call.call_id.startsWith("acp:delegate:")) return "ACP · Task";
  if (call.call_id.startsWith("acp:")) return "ACP";
  return call.call_kind === "cursor_official" ? t("Cursor 官方") : "LLM";
}

// Agent records use synthetic transport fields and fixed message/tool counts.
// Only expose observations made by the recorder or returned by the agent.
export function agentCallFields(call: CallSummary) {
  type Field = [string, string | number];
  const present = (fields: [string, string | number | null | undefined][]) =>
    fields.filter((field): field is Field => field[1] != null && String(field[1]).trim() !== "");
  const ms = (value?: number | null) => value == null ? null : `${value} ms`;
  return {
    summary: present([
      [t("调用类型"), callKindLabel(call)],
      [t("思考强度"), call.reasoning_effort],
      [t("耗时"), ms(call.duration_ms)],
      ["Total Token", call.total_tokens],
    ]),
    technical: present([
      ["Call ID", call.call_id],
      ["Run ID", call.run_id],
      ["Conversation ID", call.conversation_id],
      [t("上游模型 ID"), call.model_id],
      ["Created At", new Date(call.created_at_ms).toLocaleString()],
      ["Finish Reason", call.finish_reason],
      [t("Cursor HTTP 版本"), call.cursor_http_version],
      ["TTFB", ms(call.ttfb_ms)],
      ["TTFR", ms(call.ttfr_ms)],
      ["TTFT", ms(call.ttft_ms)],
      ["Input Token", call.input_tokens],
      ["Output Token", call.output_tokens],
      ["Cache Read Token", call.cache_read_tokens],
      ["Cache Write Token", call.cache_write_tokens],
      ["Reasoning Token", call.reasoning_tokens],
      ["Error Kind", call.error_kind],
      ["Error Message", call.error_message],
    ]),
  };
}

/**
 * Resolves which client/caller originated a recorded call from its `call_id` prefix
 * and route metadata (`Cursor` / `Grok Build`, `Claude Code`, `Codex`, `外部 API`, `模型测试`).
 */
export function resolveCallClient(
  call: Pick<CallSummary, "call_id" | "call_kind" | "route">,
): CallClientInfo {
  const id = call.call_id?.trim() ?? "";
  if (id.startsWith("acp:panel:")) {
    return { kind: "acp_panel", label: id.startsWith("acp:panel:codex:") ? "CR BYOK · Codex" : "CR BYOK · ACP" };
  }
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

export function parsePluginId(call: Pick<CallSummary, "model_hash" | "provider_url">): string | null {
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
