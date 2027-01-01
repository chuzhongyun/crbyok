import type { PluginDescriptor } from "../../../api/generated";

export function isAgent(plugin: Pick<PluginDescriptor, "id" | "source">) {
  return plugin.source === "builtin" && ["dev.crbyok.antigravity-acp", "dev.crbyok.codex-plan"].includes(plugin.id);
}

export function delegatesToAgent(plugin: PluginDescriptor) {
  return isAgent(plugin) && plugin.enabledClients?.length === 1 && plugin.enabledClients[0] === "cursor";
}

export function agentSummary(plugin: PluginDescriptor) {
  const delegate = delegatesToAgent(plugin);
  if (plugin.cursorAcp) return delegate ? t("Cursor 模型列表 · 子 Agent") : plugin.id === "dev.crbyok.codex-plan" ? t("Cursor 模型列表 · App Server") : t("Cursor 模型列表 · ACP");
  return delegate ? t("桌面助手 · Cursor 子 Agent") : t("独立桌面助手");
}
