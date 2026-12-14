import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useApiScope } from "../app/ApiScope";
import type { Locale } from "../i18n/runtime";
import { controlApi } from "./client";
import type {
  CommitSettings,
  CommitSettingsView,
  CursorErrorSettings,
  CursorErrorSettingsInput,
  DefaultHeadersPresetsResponse,
  DefaultHeadersSettings,
  DesktopSettings,
  ExternalApiSettings,
  ExternalApiSettingsInput,
  ObservabilitySettings,
  PortSettings,
  ProxySettings,
  ProxySettingsInput,
  RedactionLocalModelStatus,
  RedactionPreview,
  RedactionPreviewInput,
  RedactionSettings,
  RunMode,
  RunModeSettings,
  TabSettings,
  TokenPricingSettings,
} from "./generated";
import { apiKeys } from "./keys";

/** Prices the backend uses until the user saves their own. */
export const DEFAULT_TOKEN_PRICING: TokenPricingSettings = {
  enabled: false,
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

export const DEFAULT_REDACTION_SETTINGS: RedactionSettings = {
  enabled: false,
  record_audit_log: true,
  mask_secrets: true,
  mask_personal: false,
  shape_secrets: false,
  custom_words: [],
  custom_words_ignore_case: false,
  custom_words_whole_word: false,
  custom_rules: [],
  allowlist: [],
  actions: {},
  unmasked_providers: [],
  sensitive_route_model_id: null,
  local_model_enabled: false,
  local_model_min_score: 0.8,
};

export function useRedactionSettings() {
  const scope = useApiScope();
  return useQuery<RedactionSettings>({
    queryKey: apiKeys.settings(scope, "redaction"),
    queryFn: () => controlApi.settingsRedactionGet(),
  });
}

export function useSetRedactionSettings() {
  const scope = useApiScope();
  const client = useQueryClient();
  return useMutation({
    mutationFn: (input: RedactionSettings) => controlApi.settingsRedactionUpdate(input),
    onSuccess: (data) => {
      client.setQueryData(apiKeys.settings(scope, "redaction"), data);
    },
  });
}

export function usePreviewRedaction() {
  return useMutation<RedactionPreview, Error, RedactionPreviewInput>({
    mutationFn: (input) => controlApi.settingsRedactionPreview(input),
  });
}

export function useRedactionLocalModelStatus(enabled = true) {
  const scope = useApiScope();
  return useQuery<RedactionLocalModelStatus>({
    queryKey: apiKeys.settings(scope, "redaction-local-model"),
    queryFn: () => controlApi.settingsRedactionLocalModelStatus(),
    enabled,
    refetchInterval: (query) => (query.state.data?.state === "downloading" ? 1_000 : false),
  });
}

export function useDownloadRedactionLocalModel() {
  const scope = useApiScope();
  const client = useQueryClient();
  return useMutation({
    mutationFn: () => controlApi.settingsRedactionLocalModelDownload(),
    onSuccess: (data) => {
      client.setQueryData(apiKeys.settings(scope, "redaction-local-model"), data);
    },
  });
}

export function useDeleteRedactionLocalModel() {
  const scope = useApiScope();
  const client = useQueryClient();
  return useMutation({
    mutationFn: () => controlApi.settingsRedactionLocalModelDelete(),
    onSuccess: (data) => {
      client.setQueryData(apiKeys.settings(scope, "redaction-local-model"), data);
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

export function useCursorErrorSettings() {
  const scope = useApiScope();
  return useQuery<CursorErrorSettings>({
    queryKey: apiKeys.settings(scope, "cursor-errors"),
    queryFn: () => controlApi.settingsCursorErrorsGet(),
  });
}

export function useUpdateCursorErrorSettings() {
  const scope = useApiScope();
  const client = useQueryClient();
  return useMutation({
    mutationFn: (input: CursorErrorSettingsInput) => controlApi.settingsCursorErrorsUpdate(input),
    onSuccess: (data) => {
      client.setQueryData(apiKeys.settings(scope, "cursor-errors"), data);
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
