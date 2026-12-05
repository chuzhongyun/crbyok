import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useApiScope } from "../app/ApiScope";
import type { Locale } from "../i18n/runtime";
import { controlApi } from "./client";
import type {
  CommitSettings,
  CommitSettingsView,
  DefaultHeadersPresetsResponse,
  DefaultHeadersSettings,
  DesktopSettings,
  ExternalApiSettings,
  ExternalApiSettingsInput,
  ObservabilitySettings,
  PortSettings,
  ProxySettings,
  ProxySettingsInput,
  RunMode,
  RunModeSettings,
  TabSettings,
  TokenPricingSettings,
} from "./generated";
import { apiKeys } from "./keys";

/** Prices the backend uses until the user saves their own. */
export const DEFAULT_TOKEN_PRICING: TokenPricingSettings = {
  input_per_million: 5.0,
  output_per_million: 25.0,
  cache_read_per_million: 0.5,
  cache_write_per_million: 6.25,
};

export function useObservability() {
  const scope = useApiScope();
  return useQuery<ObservabilitySettings>({
    queryKey: apiKeys.settings(scope, "observability"),
    queryFn: () => controlApi.settingsObservabilityGet(),
  });
}

export function useSetObservability() {
  const scope = useApiScope();
  const client = useQueryClient();
  return useMutation({
    mutationFn: (detailed: boolean) => controlApi.settingsObservabilityUpdate({ detailed }),
    onSuccess: (data) => {
      client.setQueryData(apiKeys.settings(scope, "observability"), data);
      void client.invalidateQueries({ queryKey: ["byok", scope, "calls"] });
    },
  });
}

export function useRunMode() {
  const scope = useApiScope();
  return useQuery<RunModeSettings>({
    queryKey: apiKeys.settings(scope, "run-mode"),
    queryFn: () => controlApi.settingsRunModeGet(),
  });
}

export function useSetRunMode() {
  const scope = useApiScope();
  const client = useQueryClient();
  return useMutation({
    mutationFn: (run_mode: RunMode) => controlApi.settingsRunModeUpdate({ run_mode }),
    onSuccess: (data) => {
      client.setQueryData(apiKeys.settings(scope, "run-mode"), data);
    },
  });
}

export function usePorts() {
  const scope = useApiScope();
  return useQuery<PortSettings>({
    queryKey: apiKeys.settings(scope, "ports"),
    queryFn: () => controlApi.settingsPortsGet(),
  });
}

export function useSetPorts() {
  const scope = useApiScope();
  const client = useQueryClient();
  return useMutation({
    mutationFn: (ports: PortSettings) => controlApi.settingsPortsUpdate(ports),
    onSuccess: (data) => {
      client.setQueryData(apiKeys.settings(scope, "ports"), data);
    },
  });
}

export function useExternalApiSettings() {
  const scope = useApiScope();
  return useQuery<ExternalApiSettings>({
    queryKey: apiKeys.settings(scope, "external-api"),
    queryFn: () => controlApi.settingsExternalApiGet(),
  });
}

export function useSetExternalApiSettings() {
  const scope = useApiScope();
  const client = useQueryClient();
  return useMutation({
    gcTime: 0,
    mutationFn: (input: ExternalApiSettingsInput) => controlApi.settingsExternalApiUpdate(input),
    onSuccess: (data) => {
      client.setQueryData(apiKeys.settings(scope, "external-api"), data);
    },
  });
}

export function useProxySettings() {
  const scope = useApiScope();
  return useQuery<ProxySettings>({
    queryKey: apiKeys.settings(scope, "proxy"),
    queryFn: () => controlApi.settingsProxyGet(),
  });
}

export function useSetProxySettings() {
  const scope = useApiScope();
  const client = useQueryClient();
  return useMutation({
    gcTime: 0,
    mutationFn: (input: ProxySettingsInput) => controlApi.settingsProxyUpdate(input),
    onSuccess: (data) => {
      client.setQueryData(apiKeys.settings(scope, "proxy"), data);
    },
  });
}

export function useTabSettings() {
  const scope = useApiScope();
  return useQuery<TabSettings>({
    queryKey: apiKeys.settings(scope, "tab"),
    queryFn: () => controlApi.settingsTabGet(),
  });
}

export function useDefaultHeadersSettings() {
  const scope = useApiScope();
  return useQuery<DefaultHeadersSettings>({
    queryKey: apiKeys.settings(scope, "default-headers"),
    queryFn: () => controlApi.settingsDefaultHeadersGet(),
  });
}

export function useDefaultHeadersPresets(enabled = true) {
  const scope = useApiScope();
  return useQuery<DefaultHeadersPresetsResponse>({
    queryKey: apiKeys.settings(scope, "default-headers-presets"),
    queryFn: () => controlApi.settingsDefaultHeadersPresets(),
    enabled,
    staleTime: 60_000,
  });
}

export function useSetDefaultHeadersSettings() {
  const scope = useApiScope();
  const client = useQueryClient();
  return useMutation({
    mutationFn: (input: DefaultHeadersSettings) => controlApi.settingsDefaultHeadersUpdate(input),
    onSuccess: (data) => {
      client.setQueryData(apiKeys.settings(scope, "default-headers"), data);
    },
  });
}

export function useSetTabSettings() {
  const scope = useApiScope();
  const client = useQueryClient();
  return useMutation({
    mutationFn: (input: TabSettings) => controlApi.settingsTabUpdate(input),
    onSuccess: (data) => {
      client.setQueryData(apiKeys.settings(scope, "tab"), data);
    },
  });
}

export function useDesktopSettings() {
  const scope = useApiScope();
  return useQuery<DesktopSettings>({
    queryKey: apiKeys.settings(scope, "desktop"),
    queryFn: () => controlApi.settingsDesktopGet(),
  });
}

export function useSetSilentStart() {
  const scope = useApiScope();
  const client = useQueryClient();
  return useMutation({
    mutationFn: (silent_start: boolean) => controlApi.settingsDesktopUpdate({ silent_start }),
    onSuccess: (data) => {
      client.setQueryData(apiKeys.settings(scope, "desktop"), data);
    },
  });
}

export function useCommitSettings(locale: Locale) {
  const scope = useApiScope();
  return useQuery<CommitSettingsView>({
    queryKey: apiKeys.settings(scope, `commit:${locale}`),
    queryFn: () => controlApi.settingsCommitGet({ headers: { "accept-language": locale } }),
  });
}

export function useSetCommitSettings() {
  const scope = useApiScope();
  const client = useQueryClient();
  return useMutation({
    mutationFn: (input: CommitSettings) => controlApi.settingsCommitUpdate(input),
    onSuccess: () => client.invalidateQueries({ queryKey: ["byok", scope, "settings"] }),
  });
}

export function usePricing() {
  const scope = useApiScope();
  return useQuery<TokenPricingSettings>({
    queryKey: apiKeys.settings(scope, "pricing"),
    queryFn: () => controlApi.settingsPricingGet(),
  });
}

export function useSetPricing() {
  const scope = useApiScope();
  const client = useQueryClient();
  return useMutation({
    mutationFn: (pricing: TokenPricingSettings) => controlApi.settingsPricingUpdate(pricing),
    onSuccess: (data) => {
      client.setQueryData(apiKeys.settings(scope, "pricing"), data);
    },
  });
}
