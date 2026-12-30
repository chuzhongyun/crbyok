import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useApiScope } from "../app/ApiScope";
import { controlApi } from "./client";
import type {
  ClaudeCodeHarnessConfig,
  ClaudeCodeHarnessStatus,
  ClaudeDesktopHarnessConfig,
  ClaudeDesktopHarnessStatus,
  ClaudeDesktopLocalizationStatus,
  CodexHarnessConfig,
  CodexHarnessStatus,
  CursorCliHarnessStatus,
  CursorHarnessStatus,
  CursorOfficialModels,
  CursorSelfTestInput,
  CursorSelfTestReport,
  GrokCliHarnessStatus,
  HarnessConnectivityResult,
  InstallClaudeDesktopLocalizationRequest,
  LinuxCaTrustStatus,
  SwitchCursorAccountTarget,
} from "./generated";
import { apiKeys } from "./keys";

export function useCursorHarness(options?: { enabled?: boolean; watchPublicTabOutage?: boolean; watchAgentProtocol?: boolean }) {
  const scope = useApiScope();
  const watchPublicTabOutage = options?.watchPublicTabOutage ?? false;
  return useQuery<CursorHarnessStatus>({
    enabled: options?.enabled,
    queryKey: apiKeys.harness(scope),
    queryFn: () => controlApi.harnessCursorStatus(),
    refetchOnMount: "always",
    refetchOnWindowFocus: "always",
    refetchInterval: (query) => {
      const data = query.state.data;
      const state = data?.integration;
      if (state === "enabling" || state === "disabling") return 300;
      if (data?.proxy_restart_required) return 3_000;
      if (options?.watchAgentProtocol && data?.proxy_url) return data.agent_busy ? 2_000 : 5_000;
      if (watchPublicTabOutage && state === "enabled" && (data?.public_tab_outage_count ?? 0) === 0) {
        return 5_000;
      }
      return false;
    },
  });
}

export function useLinuxCaTrust(enabled = true) {
  const scope = useApiScope();
  return useQuery<LinuxCaTrustStatus>({
    queryKey: [...apiKeys.harness(scope), "linux-ca"],
    queryFn: () => controlApi.harnessLinuxCaStatus(),
    enabled,
  });
}

function useInvalidateHarness() {
  const scope = useApiScope();
  const client = useQueryClient();
  return () => client.invalidateQueries({ queryKey: ["byok", scope, "harness"] });
}

export function useInitializeCursorCa() {
  const invalidate = useInvalidateHarness();
  return useMutation({
    mutationFn: () => controlApi.harnessCursorInitializeCa(),
    onSuccess: () => invalidate(),
  });
}

export function useReinstallCursorCa() {
  const invalidate = useInvalidateHarness();
  return useMutation({
    mutationFn: (regenerate: boolean) => controlApi.harnessCursorReinstallCa({ regenerate }),
    onSuccess: () => invalidate(),
  });
}

export function useInstallLinuxCaTrust() {
  const invalidate = useInvalidateHarness();
  return useMutation({
    mutationFn: () => controlApi.harnessLinuxCaInstall(),
    onSuccess: () => invalidate(),
  });
}

export function useRemoveLinuxCaTrust() {
  const invalidate = useInvalidateHarness();
  return useMutation({
    mutationFn: () => controlApi.harnessLinuxCaRemove(),
    onSuccess: () => invalidate(),
  });
}

export function useSetCursorEnabled() {
  const invalidate = useInvalidateHarness();
  return useMutation({
    mutationFn: (enabled: boolean) => controlApi.harnessCursorSetEnabled({ enabled }),
    onSuccess: () => invalidate(),
  });
}

function useCursorPreference<T = boolean>(mutationFn: (value: T) => Promise<CursorHarnessStatus>) {
  const scope = useApiScope();
  const client = useQueryClient();
  return useMutation({
    mutationFn,
    onSuccess: (status) => {
      client.setQueryData(apiKeys.harness(scope), status);
      void client.invalidateQueries({ queryKey: ["byok", scope, "harness"] });
    },
  });
}

export function useSetCursorAutoUpdate() {
  return useCursorPreference((enabled) => controlApi.harnessCursorSetAutoUpdate({ enabled }));
}

export function useSetCursorOfficialModels() {
  return useCursorPreference<CursorOfficialModels>((mode) => controlApi.harnessCursorSetOfficialModels({ mode }));
}

export function useSetCursorHttp2() {
  return useCursorPreference((enabled) => controlApi.harnessCursorSetHttp2({ enabled }));
}

export function useSetCursorMoltenRelay() {
  return useCursorPreference((enabled) => controlApi.harnessCursorSetMoltenRelay({ enabled }));
}

export function useRestartCursor() {
  const invalidate = useInvalidateHarness();
  return useMutation({
    mutationFn: (useLocalProxy: boolean) => controlApi.harnessCursorRestart({ use_local_proxy: useLocalProxy }),
    onSuccess: () => invalidate(),
  });
}

export function useSwitchCursorAccount() {
  const scope = useApiScope();
  const client = useQueryClient();
  return useMutation({
    mutationFn: (mode: SwitchCursorAccountTarget) => controlApi.harnessCursorSwitchAccount({ mode }),
    onSuccess: (status) => {
      client.setQueryData(apiKeys.harness(scope), status);
      void client.invalidateQueries({ queryKey: ["byok", scope, "harness"] });
    },
  });
}

export function useSelfTestCursor() {
  return useMutation<CursorSelfTestReport, Error, CursorSelfTestInput>({
    mutationFn: (input) => controlApi.harnessCursorSelfTest(input),
  });
}

export function useCursorCliHarness(enabled = true) {
  const scope = useApiScope();
  return useQuery<CursorCliHarnessStatus>({
    enabled,
    queryKey: [...apiKeys.harness(scope), "cursor-cli"],
    queryFn: () => controlApi.harnessCursorCliStatus(),
    refetchOnMount: "always",
    refetchOnWindowFocus: "always",
  });
}

export function useSetCursorCliEnabled() {
  const scope = useApiScope();
  const client = useQueryClient();
  const key = [...apiKeys.harness(scope), "cursor-cli"];
  return useMutation<CursorCliHarnessStatus, Error, boolean>({
    mutationFn: (enabled) => controlApi.harnessCursorCliSetEnabled({ enabled }),
    onSuccess: (status) => {
      client.setQueryData(key, status);
      void client.invalidateQueries({ queryKey: key });
    },
  });
}

export function useGrokCliHarness(enabled = true) {
  const scope = useApiScope();
  return useQuery<GrokCliHarnessStatus>({
    enabled,
    queryKey: [...apiKeys.harness(scope), "grok-cli"],
    queryFn: () => controlApi.harnessGrokCliStatus(),
    refetchOnMount: "always",
    refetchOnWindowFocus: "always",
  });
}

export function useSetGrokCliEnabled() {
  const scope = useApiScope();
  const client = useQueryClient();
  const key = [...apiKeys.harness(scope), "grok-cli"];
  return useMutation<GrokCliHarnessStatus, Error, boolean>({
    mutationFn: (enabled) => controlApi.harnessGrokCliSetEnabled({ enabled }),
    onSuccess: (status) => {
      client.setQueryData(key, status);
      void client.invalidateQueries({ queryKey: key });
    },
  });
}

export function useCodexHarness(enabled = true) {
  const scope = useApiScope();
  return useQuery<CodexHarnessStatus>({
    enabled,
    queryKey: apiKeys.codexHarness(scope),
    queryFn: () => controlApi.harnessCodexStatus(),
    refetchOnMount: "always",
    refetchOnWindowFocus: "always",
  });
}

export function useUpdateCodexHarnessConfig() {
  const scope = useApiScope();
  const client = useQueryClient();
  return useMutation<CodexHarnessStatus, Error, CodexHarnessConfig>({
    mutationFn: (config) => controlApi.harnessCodexUpdateConfig(config),
    onSuccess: (status) => {
      client.setQueryData(apiKeys.codexHarness(scope), status);
      void client.invalidateQueries({ queryKey: apiKeys.codexHarness(scope) });
    },
  });
}

export function useSetCodexEnabled() {
  const scope = useApiScope();
  const client = useQueryClient();
  return useMutation<CodexHarnessStatus, Error, boolean>({
    mutationFn: (enabled) => controlApi.harnessCodexSetEnabled({ enabled }),
    onSuccess: (status) => {
      client.setQueryData(apiKeys.codexHarness(scope), status);
      void client.invalidateQueries({ queryKey: apiKeys.codexHarness(scope) });
    },
  });
}

export function useTestCodexHarness() {
  return useMutation<HarnessConnectivityResult, Error, void>({
    mutationFn: () => controlApi.harnessCodexTest(),
  });
}

export function useClaudeCodeHarness(enabled = true) {
  const scope = useApiScope();
  return useQuery<ClaudeCodeHarnessStatus>({
    enabled,
    queryKey: apiKeys.claudeCodeHarness(scope),
    queryFn: () => controlApi.harnessClaudeCodeStatus(),
    refetchOnMount: "always",
    refetchOnWindowFocus: "always",
  });
}

export function useUpdateClaudeCodeHarnessConfig() {
  const scope = useApiScope();
  const client = useQueryClient();
  return useMutation<ClaudeCodeHarnessStatus, Error, ClaudeCodeHarnessConfig>({
    mutationFn: (config) => controlApi.harnessClaudeCodeUpdateConfig(config),
    onSuccess: (status) => {
      client.setQueryData(apiKeys.claudeCodeHarness(scope), status);
      void client.invalidateQueries({ queryKey: apiKeys.claudeCodeHarness(scope) });
    },
  });
}

export function useSetClaudeCodeEnabled() {
  const scope = useApiScope();
  const client = useQueryClient();
  return useMutation<ClaudeCodeHarnessStatus, Error, boolean>({
    mutationFn: (enabled) => controlApi.harnessClaudeCodeSetEnabled({ enabled }),
    onSuccess: (status) => {
      client.setQueryData(apiKeys.claudeCodeHarness(scope), status);
      void client.invalidateQueries({ queryKey: apiKeys.claudeCodeHarness(scope) });
    },
  });
}

export function useTestClaudeCodeHarness() {
  return useMutation<HarnessConnectivityResult, Error, void>({
    mutationFn: () => controlApi.harnessClaudeCodeTest(),
  });
}

export function useClaudeDesktopHarness(enabled = true) {
  const scope = useApiScope();
  return useQuery<ClaudeDesktopHarnessStatus>({
    enabled,
    queryKey: [...apiKeys.claudeCodeHarness(scope), "desktop"],
    queryFn: () => controlApi.harnessClaudeDesktopStatus(),
    refetchOnMount: "always",
    refetchOnWindowFocus: "always",
    refetchInterval: (query) => (query.state.data?.restart_required ? 3_000 : false),
  });
}

export function useUpdateClaudeDesktopHarnessConfig() {
  const scope = useApiScope();
  const client = useQueryClient();
  const key = [...apiKeys.claudeCodeHarness(scope), "desktop"];
  return useMutation<ClaudeDesktopHarnessStatus, Error, ClaudeDesktopHarnessConfig>({
    mutationFn: (config) => controlApi.harnessClaudeDesktopUpdateConfig(config),
    onSuccess: (status) => { client.setQueryData(key, status); void client.invalidateQueries({ queryKey: key }); },
  });
}

export function useSetClaudeDesktopEnabled() {
  const scope = useApiScope();
  const client = useQueryClient();
  const key = [...apiKeys.claudeCodeHarness(scope), "desktop"];
  return useMutation<ClaudeDesktopHarnessStatus, Error, boolean>({
    mutationFn: (enabled) => controlApi.harnessClaudeDesktopSetEnabled({ enabled }),
    onSuccess: (status) => { client.setQueryData(key, status); void client.invalidateQueries({ queryKey: key }); },
  });
}

export function useTestClaudeDesktopHarness() {
  return useMutation<HarnessConnectivityResult, Error, void>({
    mutationFn: () => controlApi.harnessClaudeDesktopTest(),
  });
}

export function useClaudeDesktopLocalization(enabled = true) {
  const scope = useApiScope();
  return useQuery<ClaudeDesktopLocalizationStatus>({
    enabled,
    queryKey: [...apiKeys.claudeCodeHarness(scope), "desktop", "localization"],
    queryFn: () => controlApi.harnessClaudeDesktopLocalizationStatus(),
    refetchOnMount: "always",
    refetchOnWindowFocus: "always",
    refetchInterval: (query) => (query.state.data?.job?.running ? 1000 : false),
  });
}

export function useCheckClaudeDesktopLocalizationUpdate() {
  return useMutation({
    mutationFn: () => controlApi.harnessClaudeDesktopLocalizationCheckUpdate(),
    retry: false,
  });
}

export function useInstallClaudeDesktopLocalization() {
  const scope = useApiScope();
  const client = useQueryClient();
  const key = [...apiKeys.claudeCodeHarness(scope), "desktop", "localization"];
  return useMutation<ClaudeDesktopLocalizationStatus, Error, InstallClaudeDesktopLocalizationRequest>({
    mutationFn: (body) => controlApi.harnessClaudeDesktopLocalizationInstall(body),
    onSuccess: (status) => {
      client.setQueryData(key, status);
      void client.invalidateQueries({ queryKey: key });
    },
  });
}

export function useRestoreClaudeDesktopLocalization() {
  const scope = useApiScope();
  const client = useQueryClient();
  const key = [...apiKeys.claudeCodeHarness(scope), "desktop", "localization"];
  return useMutation<ClaudeDesktopLocalizationStatus, Error, void>({
    mutationFn: () => controlApi.harnessClaudeDesktopLocalizationRestore(),
    onSuccess: (status) => {
      client.setQueryData(key, status);
      void client.invalidateQueries({ queryKey: key });
    },
  });
}

/** Re-probe all clients shown in the sidebar editor. */
export function useDetectHarnesses() {
  const scope = useApiScope();
  const cache = useQueryClient();
  const desktopKey = [...apiKeys.claudeCodeHarness(scope), "desktop"];
  return useMutation({
    mutationFn: async () => {
      const headers = { "cache-control": "no-cache" };
      await Promise.all([apiKeys.harness(scope), apiKeys.codexHarness(scope), apiKeys.claudeCodeHarness(scope), desktopKey]
        .map(queryKey => cache.cancelQueries({queryKey, exact: true})));
      await Promise.allSettled([
        cache.fetchQuery({ queryKey: apiKeys.harness(scope), staleTime: 0,
          queryFn: ({signal}) => controlApi.harnessCursorStatus({headers, signal}) }),
        cache.fetchQuery({ queryKey: apiKeys.codexHarness(scope), staleTime: 0,
          queryFn: ({signal}) => controlApi.harnessCodexStatus({headers, signal}) }),
        cache.fetchQuery({ queryKey: apiKeys.claudeCodeHarness(scope), staleTime: 0,
          queryFn: ({signal}) => controlApi.harnessClaudeCodeStatus({headers, signal}) }),
        cache.fetchQuery({ queryKey: desktopKey, staleTime: 0,
          queryFn: ({signal}) => controlApi.harnessClaudeDesktopStatus({headers, signal}) }),
      ]);
    },
  });
}
