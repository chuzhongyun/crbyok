import type { ChangeTopic } from "./generated";

/**
 * Query key layout.
 *
 * Every business key starts with `byok/<backend instance>/<topic>`, which makes
 * invalidation exact: a model mutation clears the models topic of the current
 * backend and nothing else. Legacy v1 endpoints use the same layout so the
 * migration in Stage 6 only swaps the fetcher, not the cache topology.
 */
export const metaKey = ["byok-meta"] as const;

export function sessionMetaKey(epoch: number) {
  return [...metaKey, epoch] as const;
}

export function instanceKey(instanceId: string) {
  return ["byok", instanceId] as const;
}

export function topicKey(instanceId: string, topic: ChangeTopic) {
  return [...instanceKey(instanceId), topic] as const;
}

export type CallListFilters = {
  group_by?: string;
  client?: string;
  model_hash?: string | null;
  status?: string | null;
  from_ms?: number | null;
  to_ms?: number | null;
};

export const apiKeys = {
  providers: (instanceId: string) => [...topicKey(instanceId, "models"), "providers"] as const,
  models: (instanceId: string) => [...topicKey(instanceId, "models"), "list"] as const,
  calls: (instanceId: string, filters: CallListFilters) =>
    [...topicKey(instanceId, "calls"), "list", filters] as const,
  call: (instanceId: string, callId: string) =>
    [...topicKey(instanceId, "calls"), "detail", callId] as const,
  callRequest: (instanceId: string, callId: string) =>
    [...topicKey(instanceId, "calls"), "request", callId] as const,
  callResponse: (instanceId: string, callId: string) =>
    [...topicKey(instanceId, "calls"), "response", callId] as const,
  callTrace: (instanceId: string, callId: string) =>
    [...topicKey(instanceId, "calls"), "trace", callId] as const,
  harness: (instanceId: string) => [...topicKey(instanceId, "harness"), "status"] as const,
  codexHarness: (instanceId: string) => [...topicKey(instanceId, "harness"), "codex"] as const,
  claudeCodeHarness: (instanceId: string) => [...topicKey(instanceId, "harness"), "claude-code"] as const,
  plugins: (instanceId: string) => [...topicKey(instanceId, "plugins"), "catalog"] as const,
  plugin: (instanceId: string, pluginId: string) =>
    [...topicKey(instanceId, "plugins"), "detail", pluginId] as const,
  agentModels: (instanceId: string, pluginId: string) =>
    [...topicKey(instanceId, "plugins"), "agent-models", pluginId] as const,
  pluginBrowsers: (instanceId: string) => [...topicKey(instanceId, "plugins"), "browsers"] as const,
  pluginRuntime: (instanceId: string) => [...topicKey(instanceId, "plugins"), "runtime"] as const,
  pluginRegistry: (instanceId: string) => [...topicKey(instanceId, "plugins"), "registry"] as const,
  pluginInstallStatus: (instanceId: string) => [...topicKey(instanceId, "plugins"), "install-status"] as const,
  overview: (instanceId: string, range: unknown) =>
    [...topicKey(instanceId, "calls"), "overview", range] as const,
  settings: (instanceId: string, key: string) =>
    [...topicKey(instanceId, "settings"), key] as const,
  storage: (instanceId: string, key: string) =>
    [...topicKey(instanceId, "storage"), key] as const,
  about: (instanceId: string, locale: string) =>
    [...topicKey(instanceId, "meta"), "about", locale] as const,
  remoteWeb: (instanceId: string) => [...topicKey(instanceId, "remote"), "web"] as const,
  remoteStatus: (instanceId: string) =>
    [...topicKey(instanceId, "remote"), "status"] as const,
  remoteSettings: (instanceId: string) =>
    [...topicKey(instanceId, "remote"), "settings"] as const,
  remoteNotify: (instanceId: string) =>
    [...topicKey(instanceId, "remote"), "notify"] as const,
};
