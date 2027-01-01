import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useApiScope } from "../app/ApiScope";
import { controlApi, downloadControlV2Resource } from "./client";
import type {
  InstallRemotePluginRequest,
  PluginBrowserOption,
  PluginDescriptor,
  PluginImportFile,
  PluginInstallProgress,
  PluginLocalizedText,
  PluginRegistrySettings,
  PluginRuntimeStatus,
  PluginUpdateCheckInterval,
  RemotePluginCatalog,
  RemotePluginItem,
} from "./generated";
import { apiKeys } from "./keys";

export function remotePluginInstallRequest(item: RemotePluginItem): InstallRemotePluginRequest {
  return {
    source: item.source,
    id: item.id,
    name: item.name,
    packageName: item.packageName ?? undefined,
    downloadUrl: item.downloadUrl ?? undefined,
    sha256: item.sha256 ?? undefined,
    iconUrl: item.iconUrl ?? undefined,
    registryUrl: item.registryUrl,
  };
}

export function pluginText(value: PluginLocalizedText | null | undefined, locale: string): string {
  if (!value) return "";
  if (typeof value === "string") return value;
  if (value[locale]) return value[locale];
  const language = locale.split("-")[0].toLowerCase();
  for (const [key, text] of Object.entries(value)) {
    const normalized = key.toLowerCase();
    if (normalized === language || normalized.startsWith(`${language}-`)) return text;
  }
  return value["en-US"] ?? value["en"] ?? Object.values(value)[0] ?? "";
}

export function usePlugins(enabled = true) {
  const scope = useApiScope();
  return useQuery<PluginDescriptor[]>({
    enabled,
    queryKey: apiKeys.plugins(scope),
    queryFn: async () => (await controlApi.pluginsList()).items,
  });
}

export function usePlugin(
  pluginId: string | null | undefined,
  { enabled = true }: { enabled?: boolean } = {},
) {
  const scope = useApiScope();
  return useQuery<PluginDescriptor>({
    queryKey: apiKeys.plugin(scope, pluginId ?? ""),
    queryFn: () => controlApi.pluginsGet(pluginId!),
    enabled: enabled && Boolean(pluginId),
  });
}

export function useAgentModels(pluginId: string, enabled: boolean) {
  const scope = useApiScope();
  return useQuery({
    queryKey: apiKeys.agentModels(scope, pluginId),
    queryFn: ({ signal }) => controlApi.pluginsAgentModels(pluginId, { signal }),
    enabled,
    // Account changes happen on the other tab. Re-read on entry, never on focus.
    gcTime: 0,
    refetchOnWindowFocus: false,
    retry: false,
  });
}

export function usePluginBrowsers() {
  const scope = useApiScope();
  return useQuery<PluginBrowserOption[]>({
    queryKey: apiKeys.pluginBrowsers(scope),
    queryFn: async () => (await controlApi.pluginsListBrowsers()).items,
    staleTime: 60_000,
  });
}

export function usePluginRuntime({ enabled = true }: { enabled?: boolean } = {}) {
  const scope = useApiScope();
  return useQuery<PluginRuntimeStatus>({
    queryKey: apiKeys.pluginRuntime(scope),
    queryFn: () => controlApi.pluginsRuntimeStatus(),
    enabled,
    refetchInterval: (query) =>
      query.state.data?.state === "initializing" || query.state.data?.phase ? 400 : false,
  });
}

function useInvalidatePluginState() {
  const scope = useApiScope();
  const client = useQueryClient();
  return () => Promise.all([
    client.invalidateQueries({ queryKey: apiKeys.plugins(scope) }),
    client.invalidateQueries({ queryKey: apiKeys.pluginRuntime(scope) }),
  ]);
}

export function useInitializePluginRuntime() {
  const invalidate = useInvalidatePluginState();
  return useMutation({
    mutationFn: () => controlApi.pluginsRuntimeInitialize(),
    onSuccess: () => invalidate(),
  });
}

export function useCancelPluginRuntime() {
  const invalidate = useInvalidatePluginState();
  return useMutation({
    mutationFn: () => controlApi.pluginsRuntimeCancel(),
    onSuccess: () => invalidate(),
  });
}

export function useRemovePlugin() {
  const invalidate = useInvalidatePluginState();
  return useMutation({
    mutationFn: (pluginId: string) => controlApi.pluginsRemove(pluginId),
    onSuccess: () => invalidate(),
  });
}

export function useUninstallPlugin() {
  const scope = useApiScope();
  const client = useQueryClient();
  const invalidate = useInvalidatePluginState();
  return useMutation({
    mutationFn: (pluginId: string) => controlApi.pluginsUninstall(pluginId),
    onSuccess: () => Promise.all([
      invalidate(),
      client.invalidateQueries({ queryKey: apiKeys.pluginRegistry(scope) }),
    ]),
  });
}

const HOUR_MS = 3_600_000;

export function pluginUpdateCheckIntervalMs(
  interval: PluginUpdateCheckInterval | undefined,
): number | null {
  switch (interval ?? "6h") {
    case "manual":
      return null;
    case "1h":
      return HOUR_MS;
    case "6h":
      return 6 * HOUR_MS;
    case "12h":
      return 12 * HOUR_MS;
    case "24h":
      return 24 * HOUR_MS;
    case "168h":
      return 168 * HOUR_MS;
  }
}

export function usePluginRegistryCatalog({
  enabled = true,
  interval,
}: {
  enabled?: boolean;
  interval?: PluginUpdateCheckInterval;
} = {}) {
  const scope = useApiScope();
  const intervalMs = pluginUpdateCheckIntervalMs(interval);
  return useQuery<RemotePluginCatalog>({
    queryKey: apiKeys.pluginRegistry(scope),
    queryFn: () => controlApi.pluginsRegistryList(),
    enabled,
    staleTime: intervalMs ?? Infinity,
    refetchInterval: enabled && intervalMs !== null ? intervalMs : false,
    refetchOnWindowFocus: false,
    refetchOnMount: intervalMs !== null,
  });
}

export function useInstallRemotePlugin() {
  const scope = useApiScope();
  const client = useQueryClient();
  const invalidate = useInvalidatePluginState();
  return useMutation({
    mutationFn: (input: InstallRemotePluginRequest) => controlApi.pluginsRegistryInstall(input),
    onSuccess: () => Promise.all([
      invalidate(),
      client.invalidateQueries({ queryKey: apiKeys.pluginRegistry(scope) }),
    ]),
  });
}

export function usePluginInstallProgress({ enabled = false }: { enabled?: boolean } = {}) {
  const scope = useApiScope();
  return useQuery<PluginInstallProgress[]>({
    queryKey: apiKeys.pluginInstallStatus(scope),
    queryFn: async () => (await controlApi.pluginsRegistryInstallStatus()).items,
    enabled,
    refetchInterval: enabled ? 250 : false,
  });
}

export function usePluginRegistrySettings({ enabled = true }: { enabled?: boolean } = {}) {
  const scope = useApiScope();
  return useQuery<PluginRegistrySettings>({
    queryKey: apiKeys.settings(scope, "plugin-registries"),
    queryFn: () => controlApi.settingsPluginRegistriesGet(),
    enabled,
  });
}

export function useUpdatePluginRegistrySettings() {
  const scope = useApiScope();
  const client = useQueryClient();
  return useMutation({
    mutationFn: (settings: PluginRegistrySettings) =>
      controlApi.settingsPluginRegistriesUpdate(settings),
    onSuccess: (saved) => {
      const previous = client.getQueryData<PluginRegistrySettings>(
        apiKeys.settings(scope, "plugin-registries"),
      );
      client.setQueryData(apiKeys.settings(scope, "plugin-registries"), saved);
      const sourcesChanged =
        !previous
        || previous.communityEnabled !== saved.communityEnabled
        || previous.communityRegistryUrl !== saved.communityRegistryUrl
        || previous.customRegistryUrls.length !== saved.customRegistryUrls.length
        || previous.customRegistryUrls.some((url, index) => url !== saved.customRegistryUrls[index]);
      if (sourcesChanged) {
        void client.invalidateQueries({ queryKey: apiKeys.pluginRegistry(scope) });
      }
    },
  });
}

export function useRefreshPlugins() {
  const scope = useApiScope();
  const client = useQueryClient();
  return () => client.invalidateQueries({ queryKey: apiKeys.plugins(scope) });
}

export function useRefreshPlugin() {
  const scope = useApiScope();
  const client = useQueryClient();
  return (pluginId: string, { includeCatalog = false }: { includeCatalog?: boolean } = {}) =>
    Promise.all([
      client.invalidateQueries({ queryKey: apiKeys.plugin(scope, pluginId) }),
      ...(includeCatalog
        ? [client.invalidateQueries({ queryKey: apiKeys.plugins(scope) }),
          client.invalidateQueries({ queryKey: apiKeys.settings(scope, "image-generation") })]
        : []),
    ]);
}

export function exportPluginResources(pluginId: string, resourceType: string): Promise<void> {
  return downloadControlV2Resource(
    `/plugins/${encodeURIComponent(pluginId)}/resources/${encodeURIComponent(resourceType)}/export`,
    `${pluginId}-${resourceType}.json`,
  );
}

export function importPluginResources(pluginId: string, resourceType: string, files: PluginImportFile[]) {
  return controlApi.pluginsImportResources(pluginId, resourceType, { files });
}

export function submitPluginForm(
  pluginId: string,
  resourceType: string,
  methodId: string,
  values: Record<string, string>,
) {
  return controlApi.pluginsFormSubmit(pluginId, resourceType, methodId, { values });
}
