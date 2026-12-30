import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useApiScope } from "../app/ApiScope";
import { controlApi, downloadControlV2Resource, openDataDir, uploadPortableArchive } from "./client";
import type {
  QuotaStatus,
  StatisticsStorage,
  StatisticsStorageScope,
  StorageAuditEvent,
  StorageConversationList,
  StorageConversationPreview,
  StorageConversationsQuery,
  StorageJob,
  StorageJobKind,
  StoragePruneMode,
  StorageReport,
  StorageRetention,
} from "./generated";
import { apiKeys } from "./keys";

export function useStorageQuota() {
  const scope = useApiScope();
  return useQuery<QuotaStatus>({
    queryKey: apiKeys.storage(scope, "quota"),
    queryFn: () => controlApi.storageQuotaGet(),
    refetchInterval: 60_000,
  });
}

export function useUpdateStorageQuota() {
  const scope = useApiScope();
  const client = useQueryClient();
  return useMutation({
    mutationFn: (limit_bytes: number | null) => controlApi.storageQuotaUpdate({ limit_bytes }),
    onSuccess: (data) => {
      client.setQueryData(apiKeys.storage(scope, "quota"), data);
    },
  });
}

export function useStorageReport() {
  const scope = useApiScope();
  return useQuery<StorageReport>({
    queryKey: apiKeys.storage(scope, "report"),
    queryFn: () => controlApi.storageReport(),
    refetchInterval: 60_000,
  });
}

export function useStorageStatistics() {
  const scope = useApiScope();
  return useQuery<StatisticsStorage>({
    queryKey: apiKeys.storage(scope, "statistics"),
    queryFn: () => controlApi.storageStatisticsGet(),
  });
}

export function useClearStorageStatistics() {
  const scope = useApiScope();
  const client = useQueryClient();
  return useMutation({
    mutationFn: (clearScope: StatisticsStorageScope) =>
      controlApi.storageStatisticsClear({ scope: clearScope }),
    onSuccess: () => Promise.all([
      client.invalidateQueries({ queryKey: ["byok", scope, "storage"] }),
      client.invalidateQueries({ queryKey: ["byok", scope, "calls"] }),
    ]),
  });
}

export function useStorageRetention() {
  const scope = useApiScope();
  return useQuery<StorageRetention>({
    queryKey: apiKeys.storage(scope, "retention"),
    queryFn: () => controlApi.storageRetentionGet(),
  });
}

export function useUpdateStorageRetention() {
  const scope = useApiScope();
  const client = useQueryClient();
  return useMutation({
    mutationFn: (settings: StorageRetention) => controlApi.storageRetentionUpdate(settings),
    onSuccess: (data) => {
      client.setQueryData(apiKeys.storage(scope, "retention"), data);
    },
  });
}

export function useStorageConversations(query: StorageConversationsQuery = { sort: "size_desc" }) {
  const scope = useApiScope();
  return useQuery<StorageConversationList>({
    queryKey: [...apiKeys.storage(scope, "conversations"), query],
    queryFn: () => controlApi.storageConversations(query),
  });
}

export function useConversationPreview(conversationId: string | null) {
  const scope = useApiScope();
  return useQuery<StorageConversationPreview>({
    queryKey: [...apiKeys.storage(scope, "conversation-preview"), conversationId],
    enabled: Boolean(conversationId),
    queryFn: () => controlApi.storageConversationPreview(conversationId!),
  });
}

export function useClearStorageLogs() {
  const scope = useApiScope();
  const client = useQueryClient();
  return useMutation({
    mutationFn: () => controlApi.storageLogsClear(),
    onSuccess: () => client.invalidateQueries({ queryKey: ["byok", scope, "storage"] }),
  });
}

export function usePinConversation() {
  const scope = useApiScope();
  const client = useQueryClient();
  return useMutation({
    mutationFn: ({ conversationId, pinned }: { conversationId: string; pinned: boolean }) =>
      controlApi.storageConversationPin(conversationId, { pinned }),
    onSuccess: () => client.invalidateQueries({ queryKey: apiKeys.storage(scope, "conversations") }),
  });
}

export function usePruneStorage() {
  const scope = useApiScope();
  const client = useQueryClient();
  return useMutation({
    mutationFn: ({ conversationIds, mode }: { conversationIds: string[]; mode: StoragePruneMode }) =>
      controlApi.storagePrune({ conversation_ids: conversationIds, mode }),
    onSuccess: () => client.invalidateQueries({ queryKey: ["byok", scope, "storage"] }),
  });
}

export function useMaintainStorage() {
  const scope = useApiScope();
  const client = useQueryClient();
  return useMutation({
    mutationFn: (convertAutoVacuum: boolean) =>
      controlApi.storageMaintain({ convert_auto_vacuum: convertAutoVacuum }),
    onSuccess: () => client.invalidateQueries({ queryKey: ["byok", scope, "storage"] }),
  });
}

export function useStorageJobs() {
  const scope = useApiScope();
  return useQuery<StorageJob[]>({
    queryKey: apiKeys.storage(scope, "jobs"),
    queryFn: async () => (await controlApi.storageJobsList()).items,
    refetchInterval: (query) => {
      const items = query.state.data ?? [];
      return items.some((job) => job.status === "pending" || job.status === "running") ? 500 : false;
    },
  });
}

export function useStartStorageJob() {
  const scope = useApiScope();
  const client = useQueryClient();
  return useMutation({
    mutationFn: (kind: StorageJobKind) => controlApi.storageJobsStart({ kind }),
    onSuccess: () => client.invalidateQueries({ queryKey: ["byok", scope, "storage"] }),
  });
}

export function useCancelStorageJob() {
  const scope = useApiScope();
  const client = useQueryClient();
  return useMutation({
    mutationFn: (jobId: string) => controlApi.storageJobsCancel(jobId),
    onSuccess: () => client.invalidateQueries({ queryKey: apiKeys.storage(scope, "jobs") }),
  });
}

export function useStorageEvents() {
  const scope = useApiScope();
  return useQuery<StorageAuditEvent[]>({
    queryKey: apiKeys.storage(scope, "events"),
    queryFn: async () => (await controlApi.storageEventsList()).items,
  });
}

export function useResetRuntime() {
  const scope = useApiScope();
  const client = useQueryClient();
  return useMutation({
    mutationFn: () => controlApi.storageResetRuntime(),
    onSuccess: () => client.invalidateQueries({ queryKey: ["byok", scope, "storage"] }),
  });
}

export function useImportPortableArchive() {
  const scope = useApiScope();
  const client = useQueryClient();
  return useMutation({
    mutationFn: ({ file, overwrite }: { file: Blob; overwrite?: boolean }) =>
      uploadPortableArchive(file, overwrite),
    onSuccess: () => Promise.all([
      client.invalidateQueries({ queryKey: ["byok", scope, "models"] }),
      client.invalidateQueries({ queryKey: ["byok", scope, "settings"] }),
      client.invalidateQueries({ queryKey: ["byok", scope, "storage"] }),
    ]),
  });
}

export function downloadPortableArchive(includeConversations = false): Promise<void> {
  const query = includeConversations ? "?include_conversations=true" : "?include_conversations=false";
  const fallback = includeConversations ? "crbyok-portable-full-v2.zip" : "crbyok-config-v2.zip";
  return downloadControlV2Resource(`/storage/export/archive${query}`, fallback, "POST");
}

export { openDataDir };

export function downloadConversationMarkdown(conversationId: string): Promise<void> {
  return downloadControlV2Resource(
    `/storage/conversations/${encodeURIComponent(conversationId)}/export/markdown`,
    `conversation-${conversationId}.md`,
  );
}
