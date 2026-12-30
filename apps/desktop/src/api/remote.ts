import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useApiScope } from "../app/ApiScope";
import { controlApi } from "./client";
import type {
  RemoteControlSettings,
  RemoteNotifySettings,
  RemoteNotifySettingsInput,
  RemotePairingQr,
  RemoteStatus,
} from "./generated";
import { apiKeys } from "./keys";

function useInvalidateRemote() {
  const scope = useApiScope();
  const client = useQueryClient();
  return () => client.invalidateQueries({ queryKey: ["byok", scope, "remote"] });
}

export function useRemoteStatus(options?: { enabled?: boolean; poll?: boolean }) {
  const scope = useApiScope();
  const poll = options?.poll ?? false;
  return useQuery<RemoteStatus>({
    enabled: options?.enabled,
    queryKey: apiKeys.remoteStatus(scope),
    queryFn: () => controlApi.remoteStatus(),
    refetchOnMount: "always",
    refetchOnWindowFocus: "always",
    refetchInterval: (query) => {
      const data = query.state.data;
      if (data?.active_qr || data?.pending_pairing) return 1_000;
      if (poll && data?.enabled) return 3_000;
      return false;
    },
  });
}

export function useRemoteSettings() {
  const scope = useApiScope();
  return useQuery<RemoteControlSettings>({
    queryKey: apiKeys.remoteSettings(scope),
    queryFn: () => controlApi.remoteSettingsGet(),
  });
}

export function useUpdateRemoteSettings() {
  const invalidate = useInvalidateRemote();
  return useMutation({
    mutationFn: (input: RemoteControlSettings) => controlApi.remoteSettingsUpdate(input),
    onSuccess: () => invalidate(),
  });
}

export function useRemoteNotify() {
  const scope = useApiScope();
  return useQuery<RemoteNotifySettings>({
    queryKey: apiKeys.remoteNotify(scope),
    queryFn: () => controlApi.remoteNotifyGet(),
  });
}

export function useUpdateRemoteNotify() {
  const invalidate = useInvalidateRemote();
  return useMutation({
    mutationFn: (input: RemoteNotifySettingsInput) => controlApi.remoteNotifyUpdate(input),
    onSuccess: () => invalidate(),
  });
}

export function useTestRemoteNotify() {
  return useMutation({
    mutationFn: () => controlApi.remoteNotifyTest(),
  });
}

export function useStartRemotePairing() {
  const invalidate = useInvalidateRemote();
  return useMutation<RemotePairingQr>({
    mutationFn: () => controlApi.remotePairingStart(),
    onSuccess: () => invalidate(),
  });
}

export function useCancelRemotePairing() {
  const invalidate = useInvalidateRemote();
  return useMutation({
    mutationFn: () => controlApi.remotePairingCancel(),
    onSuccess: () => invalidate(),
  });
}

export function useApproveRemotePairing() {
  const invalidate = useInvalidateRemote();
  return useMutation({
    mutationFn: () => controlApi.remotePairingApprove(),
    onSuccess: () => invalidate(),
  });
}

export function useRejectRemotePairing() {
  const invalidate = useInvalidateRemote();
  return useMutation({
    mutationFn: () => controlApi.remotePairingReject(),
    onSuccess: () => invalidate(),
  });
}

export function useRemoveRemoteDevice() {
  const invalidate = useInvalidateRemote();
  return useMutation({
    mutationFn: (deviceId: string) => controlApi.remoteDeviceRemove(deviceId),
    onSuccess: () => invalidate(),
  });
}

export function useWebRemote() {
  const scope = useApiScope();
  const invalidate = useInvalidateRemote();
  const status = useQuery({
    queryKey: apiKeys.remoteWeb(scope),
    queryFn: ({ signal }) => controlApi.remoteWebStatus({ signal }),
    refetchInterval: ({ state }) => state.data?.login ? 1000 : state.data?.enabled || state.data?.revocation_pending ? 3000 : false,
    refetchOnWindowFocus: "always",
    gcTime: 0,
  });
  const action = useMutation({
    mutationFn: (run: () => Promise<void>) => run(),
    retry: false,
    onSettled: () => invalidate(),
  });
  return { status, action };
}
