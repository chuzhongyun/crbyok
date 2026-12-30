import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type {
  QuotaStatus,
  StatisticsStorage,
  StorageConversationList,
  StorageConversationPreview,
  StorageConversationsQuery,
  StorageJob,
  StorageReport,
} from "../../src/api/generated";
import { ApiScopeProvider } from "../../src/app/ApiScope";
import { StorageSettingsSection } from "../../src/features/settings/StorageSettingsSection";

type Retention = { enabled: boolean; retention_days: number };

const mocks = vi.hoisted(() => ({
  retention: undefined as Retention | undefined,
  quota: undefined as QuotaStatus | undefined,
  report: undefined as Partial<StorageReport> | undefined,
  quotaError: null as Error | null,
  quotaRefetch: vi.fn(),
  stats: undefined as StatisticsStorage | undefined,
  jobs: [] as StorageJob[],
  conversations: undefined as StorageConversationList | undefined,
  preview: undefined as StorageConversationPreview | undefined,
  lastQuery: undefined as StorageConversationsQuery | undefined,
  updateRetention: vi.fn(),
  clearLogs: vi.fn(),
  pruneStorage: vi.fn(),
  downloadPortableArchive: vi.fn(),
  openDataDir: vi.fn(),
  message: vi.fn(),
}));

vi.mock("../../src/ui/VirtualList", () => ({
  VirtualList: <TItem,>({
    items,
    empty,
    children,
  }: {
    items: TItem[];
    empty?: ReactNode;
    children: (item: TItem, index: number) => ReactNode;
  }) => (
    <div>
      {items.length === 0 ? empty : items.map((item, index) => <div key={index}>{children(item, index)}</div>)}
    </div>
  ),
}));

vi.mock("../../src/api/storage", () => {
  const query = (data?: unknown) => () => ({ data });
  const mutation = () => ({ mutateAsync: vi.fn().mockResolvedValue(undefined), isPending: false });
  return {
    downloadConversationMarkdown: vi.fn(),
    downloadPortableArchive: (...args: unknown[]) => mocks.downloadPortableArchive(...args),
    openDataDir: () => mocks.openDataDir(),
    useCancelStorageJob: mutation,
    useClearStorageLogs: () => ({ mutateAsync: mocks.clearLogs, isPending: false }),
    useClearStorageStatistics: mutation,
    useConversationPreview: (id: string | null) => ({
      data: id ? mocks.preview : undefined,
      isLoading: false,
      isError: false,
      refetch: vi.fn(),
    }),
    useImportPortableArchive: mutation,
    usePinConversation: mutation,
    usePruneStorage: () => ({ mutateAsync: mocks.pruneStorage, isPending: false }),
    useResetRuntime: mutation,
    useStartStorageJob: mutation,
    useStorageConversations: (params: StorageConversationsQuery = {}) => {
      mocks.lastQuery = params;
      return { data: mocks.conversations, isFetching: false };
    },
    useStorageEvents: query([]),
    useStorageJobs: () => ({ data: mocks.jobs }),
    useStorageQuota: () => ({
      data: mocks.quota,
      isError: Boolean(mocks.quotaError),
      error: mocks.quotaError,
      refetch: mocks.quotaRefetch,
    }),
    useStorageReport: () => ({ data: mocks.report }),
    useStorageRetention: () => ({ data: mocks.retention }),
    useStorageStatistics: () => ({ data: mocks.stats }),
    useUpdateStorageQuota: mutation,
    useUpdateStorageRetention: () => ({ mutateAsync: mocks.updateRetention, isPending: false }),
  };
});

vi.mock("../../src/ui/message", () => ({ useMessage: () => mocks.message }));

function renderStorage(onNavigateSection?: (section: "privacy" | "advanced") => void) {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  return render(
    <QueryClientProvider client={client}>
      <ApiScopeProvider instanceId="test">
        <MemoryRouter>
          <StorageSettingsSection onNavigateSection={onNavigateSection} />
        </MemoryRouter>
      </ApiScopeProvider>
    </QueryClientProvider>,
  );
}

beforeEach(() => {
  mocks.retention = undefined;
  mocks.quota = undefined;
  mocks.report = undefined;
  mocks.quotaError = null;
  mocks.quotaRefetch.mockReset().mockResolvedValue(undefined);
  mocks.stats = undefined;
  mocks.jobs = [];
  mocks.conversations = undefined;
  mocks.preview = undefined;
  mocks.lastQuery = undefined;
  mocks.updateRetention.mockReset().mockResolvedValue(undefined);
  mocks.clearLogs.mockReset().mockResolvedValue({ removed_files: 2, removed_bytes: 4096 });
  mocks.pruneStorage.mockReset().mockResolvedValue({
    outcomes: [{ conversation_id: "conv-b", disposition: "deleted", removed_messages: 30, removed_checkpoints: 1, removed_runs: 1, removed_objects: 0 }],
  });
  mocks.downloadPortableArchive.mockReset().mockResolvedValue(undefined);
  mocks.openDataDir.mockReset().mockResolvedValue(undefined);
  mocks.message.mockReset();
});

afterEach(() => {
  cleanup();
});

describe("storage auto-cleanup default", () => {
  it("shows auto cleanup as off before the setting has loaded", () => {
    renderStorage();

    const toggle = screen.getByRole("switch", { name: "自动清理过期对话" });
    expect(toggle).toHaveAttribute("aria-checked", "false");
    expect(toggle).toBeDisabled();
  });

  it("keeps auto cleanup off for a fresh install and requires confirmation before enabling", async () => {
    mocks.retention = { enabled: false, retention_days: 90 };
    renderStorage();

    const toggle = screen.getByRole("switch", { name: "自动清理过期对话" });
    expect(toggle).toHaveAttribute("aria-checked", "false");
    expect(screen.queryByText("未置顶对话保留天数")).not.toBeInTheDocument();

    fireEvent.click(toggle);
    expect(screen.getByRole("alertdialog")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "暂不开启" }));
    expect(mocks.updateRetention).not.toHaveBeenCalled();

    fireEvent.click(toggle);
    fireEvent.click(screen.getByRole("button", { name: "开启自动清理" }));
    await waitFor(() =>
      expect(mocks.updateRetention).toHaveBeenCalledWith({ enabled: true, retention_days: 90 }),
    );
  });

  it("preserves an existing user's explicit opt-in", () => {
    mocks.retention = { enabled: true, retention_days: 30 };
    renderStorage();

    expect(screen.getByRole("switch", { name: "自动清理过期对话" })).toHaveAttribute("aria-checked", "true");
    expect(screen.getByText("未置顶对话保留天数")).toBeInTheDocument();
  });
});

describe("global storage overview, jobs, archives & conversations", () => {
  it("shows actual overage while keeping the progress bar bounded", () => {
    mocks.quota = {
      enabled: true,
      configured_limit_bytes: 4 * 1024 ** 3,
      limit_bytes: 4 * 1024 ** 3,
      used_bytes: 5 * 1024 ** 3,
      database_bytes: 5080 * 1024 ** 2,
      object_bytes: 12 * 1024 ** 2,
      cache_bytes: 28 * 1024 ** 2,
      free_bytes: 120 * 1024 ** 3,
      suggested_limit_bytes: 4 * 1024 ** 3,
      level: "critical",
      local_models_bytes: 38 * 1024 ** 2,
      plugins_bytes: 16 * 1024 ** 2,
      logs_bytes: 5 * 1024 ** 2,
      config_bytes: 2 * 1024 ** 2,
      reclaimable_bytes: 30 * 1024 ** 2,
    };
    mocks.report = { auto_vacuum: 0, freelist_count: 256, page_size: 4096 };
    renderStorage(vi.fn());
    expect(screen.getByText(/数据库有 1.0 MB 空闲页/)).toBeInTheDocument();
    expect(screen.getByText(/125%/)).toBeInTheDocument();
    expect(screen.getByText(/已超出配额 1.0 GB/)).toBeInTheDocument();
    expect(screen.getByRole("progressbar")).toHaveAttribute("aria-valuenow", "100");
  });

  it("renders global breakdown, detail bytes, foreground job progress, and open-data-dir", async () => {
    mocks.quota = {
      enabled: true,
      configured_limit_bytes: 4 * 1024 ** 3,
      limit_bytes: 4 * 1024 ** 3,
      used_bytes: 148 * 1024 ** 2,
      database_bytes: 108 * 1024 ** 2,
      object_bytes: 12 * 1024 ** 2,
      cache_bytes: 28 * 1024 ** 2,
      free_bytes: 120 * 1024 ** 3,
      suggested_limit_bytes: 4 * 1024 ** 3,
      level: "normal",
      local_models_bytes: 38 * 1024 ** 2,
      plugins_bytes: 16 * 1024 ** 2,
      logs_bytes: 5 * 1024 ** 2,
      config_bytes: 2 * 1024 ** 2,
      reclaimable_bytes: 30 * 1024 ** 2,
    };
    mocks.stats = {
      call_count: 100,
      trace_count: 20,
      detailed_call_count: 50,
      detail_bytes: 100 * 1024 ** 2,
      trace_artifact_bytes: 20 * 1024 ** 2,
    };
    mocks.jobs = [{
      job_id: "job-1",
      kind: "cleanup",
      status: "running",
      progress_percent: 65,
      summary: "reclaiming database freelist",
      result_json: null,
      error_message: null,
      created_at_ms: 1_700_000_000_000,
      started_at_ms: 1_700_000_000_100,
      finished_at_ms: null,
    }];
    renderStorage(vi.fn());

    expect(screen.getByRole("progressbar")).toBeInTheDocument();
    expect(screen.getByText(/详细负载约/)).toBeInTheDocument();
    expect(screen.getByText(/正在回收数据库空闲页/)).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "打开数据目录" }));
    await waitFor(() => expect(mocks.openDataDir).toHaveBeenCalledTimes(1));

    fireEvent.click(screen.getByRole("button", { name: "清理旧日志" }));
    await waitFor(() => expect(mocks.clearLogs).toHaveBeenCalledTimes(1));

    fireEvent.click(screen.getByRole("button", { name: "导出便携归档" }));
    fireEvent.click(screen.getByRole("button", { name: "开始导出" }));
    await waitFor(() => expect(mocks.downloadPortableArchive).toHaveBeenCalledWith(false));
  });

  it("renders quota error with retry button instead of hanging", () => {
    mocks.quotaError = new Error("quota timeout");
    renderStorage();

    expect(screen.getByText(/quota timeout/)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "重试" }));
    expect(mocks.quotaRefetch).toHaveBeenCalledTimes(1);
  });

  it("renders dedicated Lite mode view without quota progress bar or GiB input", () => {
    const onNavigate = vi.fn();
    mocks.quota = {
      enabled: false,
      configured_limit_bytes: null,
      limit_bytes: 0,
      used_bytes: 0,
      database_bytes: 0,
      object_bytes: 0,
      cache_bytes: 0,
      free_bytes: null,
      suggested_limit_bytes: 0,
      level: "normal",
      local_models_bytes: 38 * 1024 ** 2,
      plugins_bytes: 12 * 1024 ** 2,
      logs_bytes: 2 * 1024 ** 2,
      config_bytes: 1024 ** 2,
      reclaimable_bytes: 0,
    };
    renderStorage(onNavigate);

    expect(screen.getByText("当前运行于轻量内存模式")).toBeInTheDocument();
    expect(screen.queryByRole("progressbar")).not.toBeInTheDocument();
    expect(screen.queryByLabelText("配额上限（GiB）")).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "切换运行模式" }));
    expect(onNavigate).toHaveBeenCalledWith("advanced");
  });

  it("supports conversation workspace badges, filters, preview modal, truncate, and bulk delete", async () => {
    mocks.conversations = {
      items: [
        {
          conversation_id: "conv-a",
          active_run_id: null,
          pinned: true,
          message_count: 10,
          payload_bytes: 4 * 1024 ** 2,
          attachment_bytes: 0,
          run_count: 2,
          last_active_ms: 1_700_000_000_000,
          preview: "修复 SSH 代理配置",
          workspace_name: "cursor-byok",
        },
        {
          conversation_id: "conv-b",
          active_run_id: null,
          pinned: false,
          message_count: 45,
          payload_bytes: 8 * 1024 ** 2,
          attachment_bytes: 6 * 1024 ** 2,
          run_count: 4,
          last_active_ms: 1_700_000_100_000,
          preview: "升级全局存储配额面板",
          workspace_name: "my-project",
        },
      ],
      total_count: 2,
      filtered_count: 2,
      total_bytes: 12 * 1024 ** 2,
      total_attachment_bytes: 6 * 1024 ** 2,
      has_more: false,
    };
    mocks.preview = {
      conversation_id: "conv-b",
      active_run_id: null,
      pinned: false,
      message_count: 45,
      payload_bytes: 8 * 1024 ** 2,
      attachment_bytes: 6 * 1024 ** 2,
      run_count: 4,
      last_active_ms: 1_700_000_100_000,
      workspace_name: "my-project",
      workspace_path: "/work/my-project",
      total_checkpoint_messages: 45,
      messages: [
        { role: "user", text: "请把存储页做完整", tool_call_count: 0, image_count: 1, image_bytes: 6 * 1024 ** 2, truncated_text: false },
      ],
    };
    renderStorage();

    expect(mocks.lastQuery?.sort).toBe("size_desc");
    expect(screen.getByText("cursor-byok")).toBeInTheDocument();
    expect(screen.getByText("my-project")).toBeInTheDocument();
    expect(screen.getByRole("checkbox", { name: "选择对话 conv-a" })).toBeDisabled();

    fireEvent.click(screen.getByRole("button", { name: "未置顶" }));
    expect(mocks.lastQuery?.filter).toBe("unpinned");

    fireEvent.click(screen.getByRole("button", { name: "按最近活跃" }));
    expect(mocks.lastQuery?.sort).toBe("updated_desc");

    // Open preview modal
    fireEvent.click(screen.getByRole("button", { name: "升级全局存储配额面板" }));
    expect(screen.getByText("请把存储页做完整")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "关闭" }));

    // Select all visible & bulk truncate
    fireEvent.click(screen.getByRole("checkbox", { name: "全选当前列表" }));
    mocks.pruneStorage.mockResolvedValueOnce({
      outcomes: [{ conversation_id: "conv-b", disposition: "truncated", removed_messages: 25, removed_checkpoints: 1, removed_runs: 0, removed_objects: 1 }],
    });
    fireEvent.click(screen.getByRole("button", { name: "批量瘦身" }));
    fireEvent.click(screen.getByRole("button", { name: "确认瘦身" }));
    await waitFor(() =>
      expect(mocks.pruneStorage).toHaveBeenCalledWith({
        conversationIds: ["conv-b"],
        mode: "truncate",
      }),
    );

    // Bulk delete
    fireEvent.click(screen.getByRole("checkbox", { name: "选择对话 conv-b" }));
    fireEvent.click(screen.getByRole("button", { name: "批量删除" }));
    fireEvent.click(screen.getByRole("button", { name: "确认删除" }));
    await waitFor(() =>
      expect(mocks.pruneStorage).toHaveBeenCalledWith({
        conversationIds: ["conv-b"],
        mode: "delete",
      }),
    );
  });
});
