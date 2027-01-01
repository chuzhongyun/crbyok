import ClaudeDesktopHarnessPage from "../../src/features/harnesses/ClaudeDesktopHarnessPage";
import { useState } from "react";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type {
  ClaudeCodeHarnessStatus,
  ClaudeDesktopHarnessStatus,
  ClaudeDesktopLocalizationStatus,
  CodexHarnessStatus,
  CursorCliHarnessStatus,
  CursorHarnessStatus,
  GrokCliHarnessStatus,
} from "../../src/api/generated";
import { ClaudeCodeHarnessPage } from "../../src/features/harnesses/ClaudeCodeHarnessPage";
import { ClaudeDesktopLocalizationCard, resetClaudeDesktopLocalizationNoticeState } from "../../src/features/harnesses/ClaudeDesktopLocalizationCard";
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
  claudeDesktopSetEnabled: vi.fn(),
  claudeDesktopUpdateConfig: vi.fn(),
  claudeDesktopTest: vi.fn(),
  claudeDesktopL10nCheck: vi.fn(),
  claudeDesktopL10nInstall: vi.fn(),
  claudeDesktopL10nRestore: vi.fn(),
  setOfficialModels: vi.fn(),
  setHttp2: vi.fn(),
  setAutoUpdate: vi.fn(),
  setMoltenRelay: vi.fn(),
  updateCursorErrors: vi.fn(),
  cursorCliSetEnabled: vi.fn(),
  grokCliSetEnabled: vi.fn(),
  message: vi.fn(),
  restart: vi.fn(),
  switchCursorAccount: vi.fn(),
  imageTest: vi.fn(),
  imageSave: vi.fn(),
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

const claudeDesktopStatus: ClaudeDesktopHarnessStatus = {
  installed: true,
  enabled: true,
  config_state: "applied",
  config_path: "/Users/test/Library/Application Support/Claude-3p/claude_desktop_config.json",
  profile_path: "/Users/test/Library/Application Support/Claude-3p/configLibrary/00000000-0000-4000-8000-000000157221.json",
  base_url: "http://127.0.0.1:52690/harness/claude-desktop",
  has_token: true,
  restart_required: false,
  active_profile_id: "00000000-0000-4000-8000-000000157221",
  active_profile_name: "CR BYOK",
  resolved_default_model_public_id: "Anthropic/claude-sonnet-4-5",
  conflict_detail: null,
  runtimes: [
    { kind: "desktop", label: "Claude Desktop", installed: true, version: "19.56994.1", path: "/Applications/Claude.app", note: null },
  ],
  config: {
    default_model_id: "m1",
    opus_model_id: null,
    sonnet_model_id: "m1",
    haiku_model_id: null,
  },
};

const claudeDesktopL10nStatus: ClaudeDesktopLocalizationStatus = {
  state: "not_applied",
  supported: true,
  installed: true,
  app_path: "/Applications/Claude.app",
  app_version: "19.56994.1",
  applied_language: null,
  applied_patch_version: null,
  applied_app_version: null,
  has_backup: false,
  cached_patch_version: null,
  source_repo: "javaht/claude-desktop-zh-cn",
  job: null,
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
  official_models: "show_all",
  http2_preferred: true,
  http1_fallback: false,
  last_agent_http_version: null,
  agent_busy: false,
  molten_relay_enabled: false,
  molten_relay_configured: false,
  molten_relay_state: "disabled",
  proxy_url: "http://127.0.0.1:8787",
  ca_install_command: "",
  cursor_running: false,
  public_tab_outage_count: 0,
  account_mode: "real",
  account_email: "dev@example.com",
  has_real_account_backup: false,
};

const emptyModelsCatalog = { items: [] };
const emptyList: never[] = [];
const tabSettingsValue = { mode: "direct" as const, address: "" };
const cursorErrorSettingsValue = { localize_enabled: true };
const reviewSettingsValue = {
  agent_review_mode: "official" as const,
  agent_review_model_id: "",
  agent_review_budget: "standard" as const,
  agent_review_prompt: "",
  auto_review_mode: "official" as const,
  auto_review_model_id: "",
  auto_review_timeout_secs: 15,
  auto_review_retry_once: true,
  auto_review_fallback_enabled: false,
  auto_review_fallback_model_id: "",
  default_agent_review_prompt: "Default Agent Review prompt.",
};
const cursorRefetch = vi.fn().mockResolvedValue({ data: cursorStatus });
const cursorHarnessResult = { data: cursorStatus, refetch: cursorRefetch };
const claudeDesktopRefetch = vi.fn().mockResolvedValue({ data: claudeDesktopStatus });
const claudeDesktopResult = { data: claudeDesktopStatus, refetch: claudeDesktopRefetch };
const claudeDesktopL10nResult = { data: claudeDesktopL10nStatus };
const cursorCliStatus: CursorCliHarnessStatus = {
  enabled: false,
  installed: true,
  binary_path: "/usr/local/bin/cursor-agent",
  config_state: "not_taken_over",
  proxy_ready: true,
  profile_paths: ["/Users/test/.zshrc"],
  env_file_path: "/Users/test/Library/Application Support/dev.crbyok.desktop/cursor-agent-proxy.env",
};
const grokCliStatus: GrokCliHarnessStatus = {
  enabled: false,
  installed: true,
  binary_path: "/usr/local/bin/grok",
  config_state: "not_taken_over",
  config_path: "/Users/test/.grok/config.toml",
  base_url: "http://127.0.0.1:52690/harness/grok/v1",
  synced_models: 0,
  has_token: false,
};
const refreshAllFn = vi.fn().mockResolvedValue(undefined);

vi.mock("../../src/api/harness", () => ({
  useCursorHarness: () => cursorHarnessResult,
  useInitializeCursorCa: () => ({ mutateAsync: vi.fn(), isPending: false }),
  useInstallLinuxCaTrust: () => ({ mutateAsync: vi.fn(), isPending: false }),
  useRestartCursor: () => ({ mutateAsync: mocks.restart, isPending: false }),
  useSwitchCursorAccount: () => ({ mutateAsync: mocks.switchCursorAccount, isPending: false }),
  useSetCursorOfficialModels: () => ({ mutateAsync: mocks.setOfficialModels, isPending: false }),
  useSetCursorHttp2: () => ({ mutateAsync: mocks.setHttp2, isPending: false }),
  useSetCursorAutoUpdate: () => ({ mutateAsync: mocks.setAutoUpdate, isPending: false }),
  useSetCursorMoltenRelay: () => ({ mutateAsync: mocks.setMoltenRelay, isPending: false }),
  useSetCursorEnabled: () => ({ mutateAsync: vi.fn(), isPending: false }),
  useCursorCliHarness: () => ({ data: cursorCliStatus }),
  useSetCursorCliEnabled: () => ({ mutateAsync: mocks.cursorCliSetEnabled, isPending: false }),
  useGrokCliHarness: () => ({ data: grokCliStatus }),
  useSetGrokCliEnabled: () => ({ mutateAsync: mocks.grokCliSetEnabled, isPending: false }),
  useCodexHarness: () => ({ data: codexStatus }),
  useSetCodexEnabled: () => ({ mutateAsync: mocks.codexSetEnabled, isPending: false }),
  useUpdateCodexHarnessConfig: () => ({ mutateAsync: mocks.codexUpdateConfig, isPending: false }),
  useTestCodexHarness: () => ({ mutateAsync: mocks.codexTest, isPending: false }),
  useClaudeCodeHarness: () => ({ data: claudeStatus }),
  useSetClaudeCodeEnabled: () => ({ mutateAsync: mocks.claudeSetEnabled, isPending: false }),
  useUpdateClaudeCodeHarnessConfig: () => ({ mutateAsync: mocks.claudeUpdateConfig, isPending: false }),
  useTestClaudeCodeHarness: () => ({ mutateAsync: mocks.claudeTest, isPending: false }),
  useClaudeDesktopHarness: () => claudeDesktopResult,
  useSetClaudeDesktopEnabled: () => ({ mutateAsync: mocks.claudeDesktopSetEnabled, isPending: false }),
  useUpdateClaudeDesktopHarnessConfig: () => ({ mutateAsync: mocks.claudeDesktopUpdateConfig, isPending: false }),
  useTestClaudeDesktopHarness: () => ({ mutateAsync: mocks.claudeDesktopTest, isPending: false }),
  useClaudeDesktopLocalization: () => claudeDesktopL10nResult,
  useCheckClaudeDesktopLocalizationUpdate: () => ({ mutateAsync: mocks.claudeDesktopL10nCheck, isPending: false }),
  useInstallClaudeDesktopLocalization: () => ({ mutateAsync: mocks.claudeDesktopL10nInstall, isPending: false }),
  useRestoreClaudeDesktopLocalization: () => ({ mutateAsync: mocks.claudeDesktopL10nRestore, isPending: false }),
}));

vi.mock("../../src/api/routingGroups", () => ({
  useRouteOptions: () => [{ value: "route:test", group: "路由组", label: "Coding · group/coding" }],
}));
vi.mock("../../src/api/models", () => ({
  useModels: () => ({ data: emptyModelsCatalog }),
  useModelCatalog: () => ({ models: emptyList }),
}));

vi.mock("../../src/api/overview", () => ({
  useRefreshAll: () => refreshAllFn,
}));

vi.mock("../../src/api/settings", () => ({
  useImageGeneration: () => ({
    view: { data: {
      settings: { mode: "fixed", model_hash: "image-a" },
      models: [{ id: "image-a", display_name: "Art", model_id: "art", type: "openai", group_name: "Test", base_url: "https://example.invalid" }],
    } },
    save: { mutate: mocks.imageSave, reset: vi.fn() },
    test: { mutate: mocks.imageTest, reset: vi.fn(), isIdle: true },
  }),
  useTabSettings: () => ({ data: tabSettingsValue }),
  useSetTabSettings: () => ({ mutateAsync: vi.fn(), isPending: false }),
  useReviewSettings: () => ({ data: reviewSettingsValue }),
  useUpdateReviewSettings: () => ({ mutateAsync: vi.fn().mockResolvedValue(reviewSettingsValue), isPending: false }),
  useCursorErrorSettings: () => ({ data: cursorErrorSettingsValue, isPending: false }),
  useUpdateCursorErrorSettings: () => ({ mutateAsync: mocks.updateCursorErrors, isPending: false }),
}));

vi.mock("../../src/api/plugins", () => ({
  usePlugins: () => ({ data: emptyList }),
  pluginText: (value: string) => value,
}));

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
  mocks.claudeDesktopSetEnabled.mockReset().mockResolvedValue({ ...claudeDesktopStatus, enabled: false, config_state: "not_taken_over" });
  mocks.claudeDesktopUpdateConfig.mockReset().mockResolvedValue(claudeDesktopStatus);
  mocks.claudeDesktopTest.mockReset().mockResolvedValue({ passed: true, model_id: "Anthropic/claude-sonnet-4-5", http_status: 200, duration_ms: 110, message: "OK" });
  mocks.claudeDesktopL10nCheck.mockReset();
  mocks.claudeDesktopL10nInstall.mockReset().mockResolvedValue({ ...claudeDesktopL10nStatus, state: "running" });
  mocks.claudeDesktopL10nRestore.mockReset().mockResolvedValue({ ...claudeDesktopL10nStatus, state: "running" });
  mocks.cursorCliSetEnabled.mockReset().mockResolvedValue({ ...cursorCliStatus, enabled: true, config_state: "applied" });
  mocks.grokCliSetEnabled.mockReset().mockResolvedValue({ ...grokCliStatus, enabled: true, config_state: "applied", synced_models: 2, has_token: true });
  mocks.message.mockReset();
  mocks.setOfficialModels.mockReset().mockResolvedValue(cursorStatus);
  mocks.setAutoUpdate.mockReset().mockResolvedValue(cursorStatus);
  mocks.setMoltenRelay.mockReset().mockResolvedValue(cursorStatus);
  mocks.updateCursorErrors.mockReset().mockResolvedValue(cursorErrorSettingsValue);
  mocks.setHttp2.mockReset().mockResolvedValue(cursorStatus);
  mocks.restart.mockReset().mockResolvedValue(cursorStatus);
  mocks.switchCursorAccount.mockReset().mockResolvedValue({
    ...cursorStatus,
    account_mode: "virtual",
    account_email: "cursor@ai.com",
    has_real_account_backup: true,
  });
  cursorHarnessResult.data = cursorStatus;
  claudeDesktopResult.data = claudeDesktopStatus;
  claudeDesktopRefetch.mockReset().mockResolvedValue({ data: claudeDesktopStatus });
  claudeDesktopL10nResult.data = claudeDesktopL10nStatus;
  resetClaudeDesktopLocalizationNoticeState();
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

  it("renders separate Claude Code and Claude Desktop pages and triggers connectivity tests", async () => {
    const {rerender}=render(
      <TestShell>
        <ClaudeCodeHarnessPage />
      </TestShell>,
    );

    expect(screen.getByText("Claude Code CLI")).toBeTruthy();
    expect(screen.queryByRole("tab", { name: "Claude Desktop" })).toBeNull();
    expect(screen.queryByText("2.1.0")).toBeNull();
    expect(screen.getByText("/Users/test/.claude/settings.json")).toBeTruthy();

    fireEvent.click(await screen.findByRole("button", { name: "测试连通性" }));
    await waitFor(() => expect(mocks.claudeTest).toHaveBeenCalledTimes(1));

    rerender(<TestShell><ClaudeDesktopHarnessPage /></TestShell>);
    expect(await screen.findByText("/Users/test/Library/Application Support/Claude-3p/configLibrary/00000000-0000-4000-8000-000000157221.json")).toBeTruthy();
    expect(screen.getByText("界面汉化")).toBeTruthy();
    fireEvent.click(await screen.findByRole("button", { name: "测试连通性" }));
    await waitFor(() => expect(mocks.claudeDesktopTest).toHaveBeenCalledTimes(1));

    fireEvent.click(screen.getByRole("button", { name: "安装汉化" }));
    fireEvent.click(await screen.findByRole("button", { name: "开始汉化" }));
    await waitFor(() =>
      expect(mocks.claudeDesktopL10nInstall).toHaveBeenCalledExactlyOnceWith({
        language: "zh-CN",
        allow_take_ownership: false,
      }),
    );
  });

  function showAppliedPack() {
    claudeDesktopL10nResult.data = {
      ...claudeDesktopL10nStatus,
      state: "applied",
      applied_language: "zh-CN",
      applied_patch_version: "1.4.39",
      has_backup: true,
    };
    render(<TestShell><ClaudeDesktopLocalizationCard onRestarted={mocks.restart} /></TestShell>);
    return screen.getByRole("button", { name: "检查更新" });
  }

  it("only checks on demand and never reapplies the current patch", async () => {
    const check = showAppliedPack();
    expect(mocks.claudeDesktopL10nCheck).not.toHaveBeenCalled();
    expect(screen.getByRole("button", { name: "应用语言" })).toBeDisabled();
    mocks.claudeDesktopL10nCheck.mockResolvedValue({
      current_version: "1.4.39", latest_version: "1.4.39", update_available: false,
    });
    fireEvent.click(check);
    await waitFor(() => expect(mocks.message).toHaveBeenCalledWith("当前汉化包 v1.4.39，暂无更新"));
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(mocks.claudeDesktopL10nInstall).not.toHaveBeenCalled();
    expect(mocks.restart).not.toHaveBeenCalled();
  });

  it("reports a failed check without falling back to an install", async () => {
    const check = showAppliedPack();
    mocks.claudeDesktopL10nCheck.mockRejectedValue(new Error("offline"));
    fireEvent.click(check);
    await waitFor(() => expect(mocks.message).toHaveBeenCalledWith(
      "检查汉化更新失败：offline", expect.anything(),
    ));
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(mocks.claudeDesktopL10nInstall).not.toHaveBeenCalled();
  });

  it("shows both versions and waits for confirmation before installing the checked release", async () => {
    const check = showAppliedPack();
    mocks.claudeDesktopL10nCheck.mockResolvedValue({
      current_version: "1.4.39", latest_version: "1.4.40", update_available: true,
    });
    fireEvent.click(check);
    const dialog = await screen.findByRole("alertdialog", { name: "更新汉化包 v1.4.39 → v1.4.40" });
    fireEvent.keyDown(dialog, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(mocks.claudeDesktopL10nInstall).not.toHaveBeenCalled();
    fireEvent.click(check);
    fireEvent.click(await screen.findByRole("button", { name: "确认更新" }));
    expect(mocks.claudeDesktopL10nInstall).toHaveBeenCalledExactlyOnceWith({
      language: "zh-CN", update_version: "1.4.40", allow_take_ownership: false,
    });
  });

  it("does not replay Claude Desktop localization completion toast across page switches", async () => {
    const completedJob = {
      running: false,
      action: "install" as const,
      phase: "completed" as const,
      language: "zh-CN" as const,
      started_at_ms: 1000,
      finished_at_ms: 2000,
      error: null,
      logs: ["done"],
    };
    claudeDesktopL10nResult.data = {
      ...claudeDesktopL10nStatus,
      state: "applied",
      applied_language: "zh-CN",
      applied_patch_version: "1.0.0",
      has_backup: true,
      job: completedJob,
    };

    const { rerender } = render(
      <TestShell>
        <ClaudeDesktopHarnessPage />
      </TestShell>,
    );

    // Switching to Claude Desktop with an already-completed historical job must not toast.
    rerender(<TestShell><ClaudeDesktopHarnessPage /></TestShell>);
    expect(await screen.findByText("界面汉化")).toBeTruthy();
    expect(mocks.message).not.toHaveBeenCalled();

    // Switching away and back still must not toast.
    rerender(<TestShell><ClaudeCodeHarnessPage /></TestShell>);
    rerender(<TestShell><ClaudeDesktopHarnessPage /></TestShell>);
    expect(await screen.findByText("界面汉化")).toBeTruthy();
    expect(mocks.message).not.toHaveBeenCalled();

    // A live running -> completed transition should toast exactly once.
    claudeDesktopL10nResult.data = {
      ...claudeDesktopL10nResult.data,
      state: "running",
      job: { ...completedJob, running: true, phase: "patching", started_at_ms: 3000, finished_at_ms: null },
    };
    rerender(
      <TestShell>
        <ClaudeDesktopHarnessPage />
      </TestShell>,
    );
    expect(mocks.message).not.toHaveBeenCalled();

    claudeDesktopL10nResult.data = {
      ...claudeDesktopL10nResult.data,
      state: "applied",
      job: { ...completedJob, running: false, phase: "completed", started_at_ms: 3000, finished_at_ms: 4000 },
    };
    rerender(
      <TestShell>
        <ClaudeDesktopHarnessPage />
      </TestShell>,
    );
    await waitFor(() => expect(mocks.message).toHaveBeenCalledTimes(1));

    // Switching tabs after completion must not replay the toast.
    rerender(<TestShell><ClaudeCodeHarnessPage /></TestShell>);
    rerender(<TestShell><ClaudeDesktopHarnessPage /></TestShell>);
    expect(await screen.findByText("界面汉化")).toBeTruthy();
    expect(mocks.message).toHaveBeenCalledTimes(1);
    expect(claudeDesktopRefetch).toHaveBeenCalledTimes(1);
  });

  it("only shows Claude Desktop restart notice when restart_required is true", async () => {
    const { rerender } = render(
      <TestShell>
        <ClaudeDesktopHarnessPage />
      </TestShell>,
    );

    rerender(<TestShell><ClaudeDesktopHarnessPage /></TestShell>);
    expect(await screen.findByText("界面汉化")).toBeTruthy();
    expect(screen.queryByText("配置已写入，完全退出并重启 Claude Desktop 后生效。")).toBeNull();
    expect(screen.queryByText("已恢复原配置，完全退出并重启 Claude Desktop 后生效。")).toBeNull();

    claudeDesktopResult.data = { ...claudeDesktopStatus, enabled: true, restart_required: true };
    rerender(
      <TestShell>
        <ClaudeDesktopHarnessPage />
      </TestShell>,
    );
    expect(screen.getByText("配置已写入，完全退出并重启 Claude Desktop 后生效。")).toBeTruthy();

    claudeDesktopResult.data = { ...claudeDesktopStatus, enabled: false, restart_required: true };
    rerender(
      <TestShell>
        <ClaudeDesktopHarnessPage />
      </TestShell>,
    );
    expect(screen.getByText("已恢复原配置，完全退出并重启 Claude Desktop 后生效。")).toBeTruthy();
  });

  it("shows degraded Cursor settings while keeping disable available", async () => {
    cursorHarnessResult.data = { ...cursorStatus, integration: "degraded", settings_applied: false };
    render(<TestShell><CursorHarnessPage /></TestShell>);
    expect(await screen.findByText("Cursor 接管状态异常，请检查 CA 和代理配置。")).toBeTruthy();
    expect(screen.getByRole("switch", { name: "关闭接管 Cursor" }).getAttribute("aria-checked")).toBe("true");
  });

  it("hides official models independently of account and protocol, including during a run", async () => {
    const page = () => <TestShell><CursorHarnessPage /></TestShell>;
    cursorHarnessResult.data = { ...cursorStatus, account_mode: "real", agent_busy: true };
    const { rerender } = render(page());
    const picker = await screen.findByRole("button", { name: "Cursor 官方模型" });
    expect(picker.textContent).toContain("全部显示");
    expect(screen.getByText("仅控制官方模型的显示，不影响 BYOK 和插件模型。")).toBeTruthy();
    expect(screen.getByText("Cursor 自动更新")).toBeTruthy();
    expect(screen.getByText("本地代理")).toBeTruthy();
    expect(screen.queryByText("本地代理地址")).toBeNull();
    expect(screen.queryByText("Cursor 通信协议")).toBeNull();
    for (const [mode, label] of [
      ["hide_auto", "仅隐藏 Auto"],
      ["auto_only", "仅保留 Auto"],
      ["hide_all", "全部隐藏"],
      ["show_all", "全部显示"],
    ] as const) {
      fireEvent.click(picker);
      expect(screen.getByRole("listbox")).toBeTruthy();
      fireEvent.keyDown(picker, { key: "ArrowDown" });
      fireEvent.keyDown(picker, { key: "Enter" });
      await waitFor(() => expect(mocks.setOfficialModels).toHaveBeenLastCalledWith(mode));
      cursorHarnessResult.data = { ...cursorStatus, official_models: mode, enabled_models: 0 };
      rerender(page());
      expect(picker.textContent).toContain(label);
    }
    expect(screen.getByText(/选择「全部隐藏」后，模型列表将为空/)).toBeTruthy();
    expect(mocks.restart).not.toHaveBeenCalled();
    expect(mocks.setHttp2).not.toHaveBeenCalled();
    expect(mocks.switchCursorAccount).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("tab",{name:"诊断"}));
    expect(screen.getByRole("button", { name: "运行自检" })).toBeTruthy();
    fireEvent.click(screen.getByRole("tab",{name:"概览"}));

  });

  it("distinguishes Agent preference from observed protocol without restarting Cursor", async () => {
    const page = () => <TestShell><CursorHarnessPage /></TestShell>;
    const { rerender } = render(page());
    const toggle = () => screen.getByRole("switch", { name: "优先使用 HTTP/2" });
    fireEvent.click(await screen.findByRole("tab", { name: "诊断" }));
    expect(screen.getByText("本地代理地址")).toBeTruthy();
    expect(await screen.findByText("等待 Agent 请求以确认实际协议")).toBeTruthy();
    expect(screen.getByText("Cursor 通信协议")).toBeTruthy();
    expect(screen.getByText(/适用于普通 IDE 和 Agents Window 中的 Agent/)).toBeTruthy();
    expect(toggle().getAttribute("aria-checked")).toBe("true");
    fireEvent.click(toggle());
    await waitFor(() => expect(mocks.setHttp2).toHaveBeenCalledWith(false));
    expect(mocks.restart).not.toHaveBeenCalled();

    cursorHarnessResult.data = { ...cursorStatus, http1_fallback: true };
    rerender(page());
    expect(screen.getByText(/已保留 HTTP\/2 偏好/)).toBeTruthy();
    expect(toggle().getAttribute("aria-checked")).toBe("true");
    expect(screen.getByText("等待 Agent 请求以确认实际协议")).toBeTruthy();
    cursorHarnessResult.data = { ...cursorStatus, last_agent_http_version: "HTTP/1.1", agent_busy: true };
    rerender(page());
    expect(screen.getByText("最近一次 Agent 请求使用 HTTP/1.1")).toBeTruthy();
    expect(toggle().hasAttribute("disabled")).toBe(true);
    fireEvent.click(toggle());
    expect(mocks.setHttp2).toHaveBeenCalledTimes(1);

    cursorHarnessResult.data = { ...cursorStatus, http2_preferred: false, proxy_url: null, integration: "disabled" };
    rerender(page());
    expect(toggle().getAttribute("aria-checked")).toBe("false");
    fireEvent.click(toggle());
    await waitFor(() => expect(mocks.setHttp2).toHaveBeenLastCalledWith(true));
  });

  it("activates the Windows relay from its title, status or switch without bypassing confirmation", async () => {
    const name = "Beta Agents Window 远端会话";
    const page = () => <TestShell><CursorHarnessPage /></TestShell>;
    const off: CursorHarnessStatus = { ...cursorStatus, platform: "windows" };
    const on: CursorHarnessStatus = {
      ...off, molten_relay_enabled: true, molten_relay_configured: true, molten_relay_state: "applied",
    };
    cursorHarnessResult.data = off;
    mocks.setMoltenRelay.mockResolvedValueOnce(on).mockResolvedValueOnce(off);
    const { rerender } = render(page());
    fireEvent.click(await screen.findByRole("tab", { name: "诊断" }));
    fireEvent.click(screen.getByText("实验性功能"));
    const row = within(screen.getByText(name).closest("details")!);
    for (const target of [row.getByText(name), row.getByRole("switch", { name })]) {
      fireEvent.click(target);
      fireEvent.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "取消" }));
    }
    fireEvent.click(row.getByText("未开启"));
    expect(mocks.setMoltenRelay).not.toHaveBeenCalled();
    fireEvent.click(await screen.findByRole("button", { name: "确认开启" }));
    await waitFor(() => expect(mocks.setMoltenRelay).toHaveBeenCalledExactlyOnceWith(true));
    cursorHarnessResult.data = on;
    rerender(page());
    fireEvent.click(row.getByText("已生效"));
    await waitFor(() => expect(mocks.setMoltenRelay).toHaveBeenNthCalledWith(2, false));
    expect(mocks.setMoltenRelay).toHaveBeenCalledTimes(2);
    for (const state of ["native_supported", "not_installed"] as const) {
      cursorHarnessResult.data = { ...off, molten_relay_state: state };
      rerender(page());
      fireEvent.click(row.getByText(name));
      expect(screen.queryByRole("alertdialog")).toBeNull();
      expect(mocks.setMoltenRelay).toHaveBeenCalledTimes(2);
    }
  });

  it("connects the other Windows Cursor settings to the correct switch", async () => {
    cursorHarnessResult.data = { ...cursorStatus, platform: "windows" };
    render(<TestShell><CursorHarnessPage /></TestShell>);
    fireEvent.click(await screen.findByText("Cursor 自动更新"));
    expect(mocks.setAutoUpdate).toHaveBeenCalledExactlyOnceWith(true);
    fireEvent.click(screen.getByText("Cursor CLI (cursor-agent)", { exact: false }));
    expect(mocks.cursorCliSetEnabled).toHaveBeenCalledExactlyOnceWith(true);
    fireEvent.click(screen.getByText("Grok CLI (grok)", { exact: false }));
    expect(mocks.grokCliSetEnabled).toHaveBeenCalledExactlyOnceWith(true);
    fireEvent.click(screen.getByRole("tab", { name: "功能" }));
    fireEvent.click(screen.getByText("本地化 Cursor 错误提示"));
    expect(mocks.updateCursorErrors).toHaveBeenCalledExactlyOnceWith({ localize_enabled: false });
    fireEvent.click(screen.getByRole("tab", { name: "诊断" }));
    fireEvent.click(screen.getByText("Cursor 通信协议"));
    expect(mocks.setHttp2).toHaveBeenCalledExactlyOnceWith(false);
    expect(mocks.setMoltenRelay).not.toHaveBeenCalled();
  });

  it("asks for explicit Windows proxy launch on every restart", async () => {
    cursorHarnessResult.data = { ...cursorStatus, platform: "windows" };
    render(<TestShell><CursorHarnessPage /></TestShell>);
    fireEvent.click(await screen.findByRole("tab", {name:"诊断"}));
    const restart = await screen.findByRole("button", { name: "重启 Cursor" });
    fireEvent.click(restart);
    const toggle = await screen.findByRole("switch", { name: "通过本地代理启动 Cursor" });
    expect(toggle.getAttribute("aria-checked")).toBe("false");
    fireEvent.click(toggle);
    expect(mocks.restart).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "代理启动" }));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(mocks.restart).toHaveBeenCalledExactlyOnceWith(true);
    fireEvent.click(restart);
    fireEvent.click(await screen.findByRole("button", { name: "普通启动" }));
    await waitFor(() => expect(mocks.restart).toHaveBeenLastCalledWith(false));
  });

  it("allows recovery even if the CA gate blocks normal controls", async () => {
    cursorHarnessResult.data = {
      ...cursorStatus, platform: "windows", ca: "missing", integration: "disabled",
      settings_applied: false, proxy_url: null, proxy_restart_required: true,
    };
    const page = <TestShell><CursorHarnessPage /></TestShell>;
    const { rerender } = render(page);
    fireEvent.click(await screen.findByRole("button", { name: "选择启动方式" }));
    expect(mocks.restart).not.toHaveBeenCalled();
    fireEvent.click(await screen.findByRole("button", { name: "普通启动" }));
    await waitFor(() => expect(mocks.restart).toHaveBeenCalledExactlyOnceWith(false));
    cursorHarnessResult.data = { ...cursorHarnessResult.data, proxy_restart_required: false };
    rerender(<TestShell><CursorHarnessPage /></TestShell>);
    expect(screen.queryByRole("button", { name: "选择启动方式" })).toBeNull();
  });

  it("offers only normal launch with Windows takeover off", async () => {
    cursorHarnessResult.data = { ...cursorStatus, platform: "windows", integration: "disabled", settings_applied: false, proxy_url: null };
    render(<TestShell><CursorHarnessPage /></TestShell>);
    fireEvent.click(await screen.findByRole("tab", {name:"诊断"}));
    fireEvent.click(await screen.findByRole("button", { name: "重启 Cursor" }));
    expect(await screen.findByRole("button", { name: "普通启动" })).toBeTruthy();
    expect(screen.queryByRole("switch", { name: "通过本地代理启动 Cursor" })).toBeNull();
    expect(mocks.restart).not.toHaveBeenCalled();
  });

  it("renders CursorHarnessPage with tabs for takeover, features, and experimental", async () => {
    render(
      <TestShell>
        <CursorHarnessPage />
      </TestShell>,
    );

    expect(await screen.findByText("本地 CA 证书")).toBeTruthy();
    expect(screen.getByText("Cursor 账号")).toBeTruthy();
    expect(screen.getByText("真实账号（dev@example.com）")).toBeTruthy();
    expect(screen.getByText("Cursor 自动更新")).toBeTruthy();
    expect(screen.getByText("命令行工具接管")).toBeTruthy();
    expect(screen.queryByRole("tab", { name: "存储管理" })).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "切到虚拟账号" }));
    fireEvent.click(await screen.findByRole("button", { name: "确认并重启 Cursor" }));
    await waitFor(() => expect(mocks.switchCursorAccount).toHaveBeenCalledExactlyOnceWith("virtual"));

    fireEvent.click(screen.getByRole("switch", { name: "Cursor CLI（cursor-agent）接管" }));
    await waitFor(() => expect(mocks.cursorCliSetEnabled).toHaveBeenCalledExactlyOnceWith(true));
    fireEvent.click(screen.getByRole("switch", { name: "Grok CLI（grok）接管" }));
    await waitFor(() => expect(mocks.grokCliSetEnabled).toHaveBeenCalledExactlyOnceWith(true));

    fireEvent.click(screen.getByRole("tab", { name: "功能" }));
    expect(screen.getByText("Tab 补全")).toBeTruthy();
    expect(screen.getByText("生成提交信息")).toBeTruthy();
    expect(screen.getByText("代码审查与自动审批")).toBeTruthy();
    expect(screen.getByText("错误提示")).toBeTruthy();
    expect(screen.getByText("图片生成模型")).toBeTruthy();
    expect(screen.getByText(/在对话中确认后才会生图/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "编辑" })).toBeNull();
    expect(screen.queryByRole("button", { name: "提示词设置" })).toBeNull();
    expect(screen.queryByRole("button", { name: "测试生图" })).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Tab 补全" }));
    fireEvent.click(screen.getByRole("button", { name: "取消" }));
    fireEvent.click(screen.getByRole("button", { name: "Agent Review 模式" }));
    expect(screen.getByRole("button", { name: "提示词设置" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "取消" }));
    fireEvent.click(screen.getByRole("button", { name: "图片生成模型" }));
    fireEvent.click(screen.getByRole("button", { name: "测试生图" }));
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "取消" }));
    expect(mocks.imageTest).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "测试生图" }));
    fireEvent.click(screen.getByRole("button", { name: "确认费用并生成" }));
    expect(mocks.imageTest).toHaveBeenCalledExactlyOnceWith("image-a");
    expect(mocks.imageSave).not.toHaveBeenCalled();
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "取消" }));
    fireEvent.click(screen.getByRole("button", { name: "取消" }));

    const experimentalTab = screen.getByRole("tab", { name: "诊断" });
    expect(experimentalTab.querySelector("[data-experimental-indicator]")).not.toBeNull();
    fireEvent.click(experimentalTab);
    fireEvent.click(screen.getByText("实验性功能"));
    expect(screen.getByText("远端会话兼容")).toBeTruthy();
    expect(screen.getByText("Beta Agents Window 远端会话")).toBeTruthy();
  });
});
