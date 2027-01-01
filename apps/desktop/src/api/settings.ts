import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { writeDockIconMode } from "../app/native/appLifecycle";
import { useApiScope } from "../app/ApiScope";
import type { Locale } from "../i18n/runtime";
import { controlApi } from "./client";
import type {
  ImageGenerationSettings,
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
  ReviewSettings,
  ReviewSettingsView,
  RunMode,
  RunModeSettings,
  TabSettings,
} from "./generated";
import { apiKeys } from "./keys";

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

export const PUBLIC_TAB_SERVICE_URL = "https://crbyok-tab.cznova.com/";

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

export function useDesktopSettings(enabled: boolean) {
  const scope = useApiScope();
  return useQuery<DesktopSettings>({
    enabled,
    queryKey: apiKeys.settings(scope, "desktop"),
    queryFn: () => controlApi.settingsDesktopGet(),
  });
}

export function useSetDockIconMode() {
  const scope = useApiScope();
  const client = useQueryClient();
  return useMutation({
    mutationFn: writeDockIconMode,
    onSuccess: (_, mode) => {
      client.setQueryData<DesktopSettings>(apiKeys.settings(scope, "desktop"), (current) =>
        current && { ...current, dock_icon_mode: mode });
    },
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

export function useReviewSettings() {
  const scope = useApiScope();
  return useQuery<ReviewSettingsView>({
    queryKey: apiKeys.settings(scope, "review"),
    queryFn: () => controlApi.settingsReviewGet(),
  });
}

export function useUpdateReviewSettings() {
  const scope = useApiScope();
  const client = useQueryClient();
  const key = apiKeys.settings(scope, "review");
  return useMutation({
    mutationFn: (input: ReviewSettings) => controlApi.settingsReviewUpdate(input),
    onSuccess: (data) => {
      client.setQueryData(key, data);
    },
  });
}

export function useImageGeneration() {
  const scope = useApiScope();
  const client = useQueryClient();
  const queryKey = apiKeys.settings(scope, "image-generation");
  const view = useQuery({
    queryKey,
    queryFn: () => controlApi.settingsImageGenerationGet(),
    refetchOnMount: "always",
  });
  const save = useMutation({
    mutationFn: (settings: ImageGenerationSettings) => controlApi.settingsImageGenerationUpdate(settings),
    onSuccess: (data) => client.setQueryData(queryKey, data),
  });
  const test = useMutation({
    gcTime: 0,
    retry: false,
    mutationFn: (model_hash: string) => controlApi.settingsImageGenerationTest({ model_hash, confirm_paid: true }),
  });
  return { view, save, test };
}
