import { useState } from "react";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type {
  ClaudeCodeHarnessStatus,
  CodexHarnessStatus,
  CursorHarnessStatus,
} from "../../src/api/generated";
import { ClaudeCodeHarnessPage } from "../../src/features/harnesses/ClaudeCodeHarnessPage";
import { CodexHarnessPage } from "../../src/features/harnesses/CodexHarnessPage";
import { CursorHarnessPage } from "../../src/features/harnesses/cursor/CursorHarnessPage";
import { PageActionsTarget } from "../../src/shell/PageActions";
import { TooltipProvider } from "../../src/ui/Tooltip";

function TestShell({ children }: { children: React.ReactNode }) {
  const [left, setLeft] = useState<HTMLDivElement | null>(null);
  const [right, setRight] = useState<HTMLDivElement | null>(null);
  return (
    <MemoryRouter>
      <TooltipProvider>
        <div ref={setLeft} />
        <div ref={setRight} />
        <PageActionsTarget.Provider value={{ left, right, setHidden: () => {} }}>
          {children}
        </PageActionsTarget.Provider>
      </TooltipProvider>
    </MemoryRouter>
  );
}

const mocks = vi.hoisted(() => ({
  codexSetEnabled: vi.fn(),
  codexUpdateConfig: vi.fn(),
  codexTest: vi.fn(),
  claudeSetEnabled: vi.fn(),
  claudeUpdateConfig: vi.fn(),
  claudeTest: vi.fn(),
  message: vi.fn(),
}));

const codexStatus: CodexHarnessStatus = {
  enabled: false,
  config_state: "not_taken_over",
  config_path: "/Users/test/.codex/config.toml",
  base_url: "http://127.0.0.1:52690/harness/codex/v1",
  has_token: true,
  resolved_model_public_id: "OpenAI/gpt-5.4",
  conflict_detail: null,
  runtimes: [
    { kind: "cli", label: "Codex CLI", installed: true, version: "0.28.0", path: "/opt/homebrew/bin/codex", note: null },
    { kind: "desktop", label: "Codex App", installed: true, version: null, path: "/Applications/Codex.app", note: "desktop_shared_config" },
  ],
  config: {
    default_model_id: "m1",
    reasoning_effort: "high",
  },
};

const claudeStatus: ClaudeCodeHarnessStatus = {
  enabled: true,
  config_state: "applied",
  config_path: "/Users/test/.claude/settings.json",
  onboarding_path: "/Users/test/.claude.json",
  base_url: "http://127.0.0.1:52690/harness/claude-code",
  has_token: true,
  resolved_default_model_public_id: "Anthropic/claude-sonnet-4-5",
  conflict_detail: null,
  runtimes: [
    { kind: "cli", label: "Claude Code CLI", installed: true, version: "2.1.0", path: "/opt/homebrew/bin/claude", note: null },
    { kind: "desktop", label: "Claude Desktop", installed: false, version: null, path: null, note: "claude_desktop_isolation_hint" },
  ],
  config: {
    default_model_id: "m1",
    opus_model_id: null,
    sonnet_model_id: "m1",
    haiku_model_id: null,
    skip_onboarding: true,
  },
};

const cursorStatus: CursorHarnessStatus = {
  platform: "macos",
  cursor_version: "3.33.30",
  compatibility: "in_range",
  ca: "ready",
  configured_models: 2,
  enabled_models: 1,
  integration: "enabled",
  settings_applied: true,
  auto_update_enabled: false,
  proxy_url: "http://127.0.0.1:8787",
  ca_install_command: "",
  cursor_running: false,
  public_tab_outage_count: 0,
};

const emptyModelsCatalog = { items: [] };
const emptyList: never[] = [];
const tabSettingsValue = { mode: "direct" as const, address: "" };
const cursorErrorSettingsValue = { localize_enabled: true };
const cursorRefetch = vi.fn().mockResolvedValue({ data: cursorStatus });
const cursorHarnessResult = { data: cursorStatus, refetch: cursorRefetch };
const refreshAllFn = vi.fn().mockResolvedValue(undefined);

vi.mock("../../src/api/harness", () => ({
  useCursorHarness: () => cursorHarnessResult,
  useInitializeCursorCa: () => ({ mutateAsync: vi.fn(), isPending: false }),
  useInstallLinuxCaTrust: () => ({ mutateAsync: vi.fn(), isPending: false }),
  useRestartCursor: () => ({ mutateAsync: vi.fn(), isPending: false }),
  useSetCursorAutoUpdate: () => ({ mutateAsync: vi.fn(), isPending: false }),
  useSetCursorEnabled: () => ({ mutateAsync: vi.fn(), isPending: false }),
  useCodexHarness: () => ({ data: codexStatus }),
  useSetCodexEnabled: () => ({ mutateAsync: mocks.codexSetEnabled, isPending: false }),
  useUpdateCodexHarnessConfig: () => ({ mutateAsync: mocks.codexUpdateConfig, isPending: false }),
  useTestCodexHarness: () => ({ mutateAsync: mocks.codexTest, isPending: false }),
  useClaudeCodeHarness: () => ({ data: claudeStatus }),
  useSetClaudeCodeEnabled: () => ({ mutateAsync: mocks.claudeSetEnabled, isPending: false }),
  useUpdateClaudeCodeHarnessConfig: () => ({ mutateAsync: mocks.claudeUpdateConfig, isPending: false }),
  useTestClaudeCodeHarness: () => ({ mutateAsync: mocks.claudeTest, isPending: false }),
}));

vi.mock("../../src/api/models", () => ({
  useModels: () => ({ data: emptyModelsCatalog }),
  useModelCatalog: () => ({ models: emptyList }),
}));

vi.mock("../../src/api/overview", () => ({
  useRefreshAll: () => refreshAllFn,
}));

vi.mock("../../src/api/settings", () => ({
  useTabSettings: () => ({ data: tabSettingsValue }),
  useSetTabSettings: () => ({ mutateAsync: vi.fn(), isPending: false }),
  useCursorErrorSettings: () => ({ data: cursorErrorSettingsValue, isPending: false }),
  useUpdateCursorErrorSettings: () => ({ mutateAsync: vi.fn(), isPending: false }),
}));

vi.mock("../../src/api/plugins", () => ({
  usePlugins: () => ({ data: emptyList }),
  pluginText: (value: string) => value,
}));

vi.mock("../../src/api/storage", () => {
  const query = (data?: unknown) => () => ({ data });
  const mutation = () => ({ mutateAsync: vi.fn().mockResolvedValue(undefined), isPending: false });
  return {
    downloadConversationMarkdown: vi.fn(),
    downloadPortableArchive: vi.fn(),
    useCancelStorageJob: mutation,
    useClearStorageStatistics: mutation,
    useImportPortableArchive: mutation,
    usePinConversation: mutation,
    usePruneStorage: mutation,
    useResetRuntime: mutation,
    useStartStorageJob: mutation,
    useStorageConversations: query([]),
    useStorageEvents: query([]),
    useStorageJobs: query([]),
    useStorageQuota: query(undefined),
    useStorageReport: query(undefined),
    useStorageRetention: query({ enabled: false, retention_days: 90 }),
    useStorageStatistics: query(undefined),
    useUpdateStorageQuota: mutation,
    useUpdateStorageRetention: mutation,
  };
});

vi.mock("../../src/api/client", () => ({
  controlApi: {
    settingsCommitGet: vi.fn().mockResolvedValue({
      model_id: "",
      prompt: "",
      default_prompt: "default",
      prompt_locale: "zh-CN",
    }),
    settingsCommitUpdate: vi.fn(),
    harnessCursorSelfTest: vi.fn(),
    harnessCursorReinstallCa: vi.fn(),
    harnessLinuxCaStatus: vi.fn(),
    harnessLinuxCaRemove: vi.fn(),
  },
  copyTextToClipboard: vi.fn().mockResolvedValue(undefined),
}));

vi.mock("../../src/ui/message", () => ({
  useMessage: () => mocks.message,
}));

beforeEach(() => {
  mocks.codexSetEnabled.mockReset().mockResolvedValue({ ...codexStatus, enabled: true, config_state: "applied" });
  mocks.codexUpdateConfig.mockReset().mockResolvedValue(codexStatus);
  mocks.codexTest.mockReset().mockResolvedValue({ passed: true, model_id: "OpenAI/gpt-5.4", http_status: 200, duration_ms: 120, message: "OK" });
  mocks.claudeSetEnabled.mockReset().mockResolvedValue({ ...claudeStatus, enabled: false, config_state: "not_taken_over" });
  mocks.claudeUpdateConfig.mockReset().mockResolvedValue(claudeStatus);
  mocks.claudeTest.mockReset().mockResolvedValue({ passed: true, model_id: "Anthropic/claude-sonnet-4-5", http_status: 200, duration_ms: 140, message: "OK" });
  mocks.message.mockReset();
});

afterEach(() => {
  cleanup();
});

describe("CodexHarnessPage and ClaudeCodeHarnessPage", () => {
  it("renders Codex CLI & Desktop runtimes and triggers connectivity test", async () => {
    render(
      <TestShell>
        <CodexHarnessPage />
      </TestShell>,
    );

    expect(screen.getByText("Codex CLI")).toBeTruthy();
    expect(screen.getByText("Codex App")).toBeTruthy();
    expect(screen.queryByText("0.28.0")).toBeNull();
    expect(screen.getByText("/Users/test/.codex/config.toml")).toBeTruthy();

    fireEvent.click(await screen.findByRole("button", { name: "测试连通性" }));
    await waitFor(() => expect(mocks.codexTest).toHaveBeenCalledTimes(1));
  });

  it("renders Claude Code runtimes, slot config, and triggers connectivity test", async () => {
    render(
      <TestShell>
        <ClaudeCodeHarnessPage />
      </TestShell>,
    );

    expect(screen.getByText("Claude Code CLI")).toBeTruthy();
    expect(screen.getByText("Claude Desktop")).toBeTruthy();
    expect(screen.queryByText("2.1.0")).toBeNull();
    expect(screen.getByText("/Users/test/.claude/settings.json")).toBeTruthy();

    fireEvent.click(await screen.findByRole("button", { name: "测试连通性" }));
    await waitFor(() => expect(mocks.claudeTest).toHaveBeenCalledTimes(1));
  });

  it("renders CursorHarnessPage with tabs for takeover, features, and storage", async () => {
    render(
      <TestShell>
        <CursorHarnessPage />
      </TestShell>,
    );

    expect(await screen.findByText("本地 CA 证书")).toBeTruthy();
    expect(screen.getByText("Cursor 自动更新")).toBeTruthy();

    fireEvent.click(screen.getByRole("tab", { name: "功能配置" }));
    expect(screen.getByText("TAB 设置")).toBeTruthy();
    expect(screen.getByText("Commit 提交代码模型设置")).toBeTruthy();
    expect(screen.getByText("错误提示")).toBeTruthy();

    fireEvent.click(screen.getByRole("tab", { name: "存储管理" }));
    expect(screen.getByText("存储配额与占用")).toBeTruthy();
    expect(screen.getByText("清理与归档")).toBeTruthy();
    expect(screen.getByText("对话历史与置顶保护")).toBeTruthy();
  });
});
