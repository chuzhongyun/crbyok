import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useApiScope } from "../app/ApiScope";
import { controlApi, downloadControlV2Resource } from "./client";
import type {
  CursorHarnessStatus,
  CursorSelfTestInput,
  CursorSelfTestReport,
  LinuxCaTrustStatus,
} from "./generated";
import { apiKeys } from "./keys";

export function useCursorHarness(options?: { watchPublicTabOutage?: boolean }) {
  const scope = useApiScope();
  const watchPublicTabOutage = options?.watchPublicTabOutage ?? false;
  return useQuery<CursorHarnessStatus>({
    queryKey: apiKeys.harness(scope),
    queryFn: () => controlApi.harnessCursorStatus(),
    refetchOnMount: "always",
    refetchOnWindowFocus: "always",
    refetchInterval: (query) => {
      const data = query.state.data;
      const state = data?.integration;
      if (state === "enabling" || state === "disabling") return 300;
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

export function useSetCursorAutoUpdate() {
  const scope = useApiScope();
  const client = useQueryClient();
  return useMutation({
    mutationFn: (enabled: boolean) => controlApi.harnessCursorSetAutoUpdate({ enabled }),
    onSuccess: (status) => {
      client.setQueryData(apiKeys.harness(scope), status);
      void client.invalidateQueries({ queryKey: ["byok", scope, "harness"] });
    },
  });
}

export function useRestartCursor() {
  const invalidate = useInvalidateHarness();
  return useMutation({
    mutationFn: () => controlApi.harnessCursorRestart(),
    onSuccess: () => invalidate(),
  });
}

export function useSelfTestCursor() {
  return useMutation<CursorSelfTestReport, Error, CursorSelfTestInput>({
    mutationFn: (input) => controlApi.harnessCursorSelfTest(input),
  });
}

export function downloadDiagnostics(): Promise<void> {
  return downloadControlV2Resource("/diagnostics", "crbyok-diagnostics.zip");
}
