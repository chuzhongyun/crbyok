import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useApiScope } from "../app/ApiScope";
import { controlApi, downloadControlV2Resource } from "./client";
import type {
  InstallRemotePluginRequest,
  PluginDescriptor,
  PluginImportFile,
  PluginInstallProgress,
  PluginLocalizedText,
  PluginRegistrySettings,
  PluginRuntimeStatus,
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

export function usePlugins() {
  const scope = useApiScope();
  return useQuery<PluginDescriptor[]>({
    queryKey: apiKeys.plugins(scope),
    queryFn: async () => (await controlApi.pluginsList()).items,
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

export function usePluginRegistryCatalog({ enabled = true }: { enabled?: boolean } = {}) {
  const scope = useApiScope();
  return useQuery<RemotePluginCatalog>({
    queryKey: apiKeys.pluginRegistry(scope),
    queryFn: () => controlApi.pluginsRegistryList(),
    enabled,
    staleTime: 60_000,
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
  return useQuery<PluginInstallProgress | null>({
    queryKey: apiKeys.pluginInstallStatus(scope),
    queryFn: () => controlApi.pluginsRegistryInstallStatus(),
    enabled,
    refetchInterval: enabled ? 250 : false,
  });
}

export function usePluginRegistrySettings() {
  const scope = useApiScope();
  return useQuery<PluginRegistrySettings>({
    queryKey: apiKeys.settings(scope, "plugin-registries"),
    queryFn: () => controlApi.settingsPluginRegistriesGet(),
  });
}

export function useUpdatePluginRegistrySettings() {
  const scope = useApiScope();
  const client = useQueryClient();
  return useMutation({
    mutationFn: (settings: PluginRegistrySettings) =>
      controlApi.settingsPluginRegistriesUpdate(settings),
    onSuccess: (saved) => {
      client.setQueryData(apiKeys.settings(scope, "plugin-registries"), saved);
      void client.invalidateQueries({ queryKey: apiKeys.pluginRegistry(scope) });
    },
  });
}

export function useRefreshPlugins() {
  const scope = useApiScope();
  const client = useQueryClient();
  return () => client.invalidateQueries({ queryKey: apiKeys.plugins(scope) });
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
