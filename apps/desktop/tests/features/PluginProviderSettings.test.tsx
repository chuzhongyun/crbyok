import {MemoryRouter} from "react-router-dom";
import type { ReactNode } from "react";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { PluginBrowserOption, PluginDescriptor, PluginResourceDescriptor } from "../../src/api/generated";
import { PluginProviderDetailView } from "../../src/features/providers/PluginProviderDetailView";
import { AccountAddDrawer } from "../../src/features/providers/accounts/AccountAddDrawer";

const {
  pluginsUpdateResourceSettingsMock,
  pluginsUpdateSettingsMock,
  pluginsOAuthBeginMock,
  pluginsOpenUrlMock,
  openExternalUrlMock,
  refreshPluginMock,
  usePluginMock,
  useAgentModelsMock,
  usePluginBrowsersMock,
} = vi.hoisted(() => ({
  pluginsUpdateResourceSettingsMock: vi.fn(),
  pluginsUpdateSettingsMock: vi.fn(),
  pluginsOAuthBeginMock: vi.fn(),
  pluginsOpenUrlMock: vi.fn(),
  openExternalUrlMock: vi.fn(),
  refreshPluginMock: vi.fn(),
  usePluginMock: vi.fn(),
  useAgentModelsMock: vi.fn(),
  usePluginBrowsersMock: vi.fn(),
}));

vi.mock("../../src/api/client", () => ({
  controlApi: {
    pluginsUpdateResourceSettings: pluginsUpdateResourceSettingsMock,
    pluginsUpdateSettings: pluginsUpdateSettingsMock,
    pluginsOAuthBegin: pluginsOAuthBeginMock,
    pluginsOAuthPoll: vi.fn().mockResolvedValue({ status: "pending", pollIntervalMs: 60_000 }),
    pluginsOpenUrl: pluginsOpenUrlMock,
  },
  copyTextToClipboard: vi.fn().mockResolvedValue(undefined),
  openExternalUrl: openExternalUrlMock,
}));

vi.mock("../../src/api/plugins", () => ({
  pluginText: (value: unknown) => (typeof value === "string" ? value : "账号"),
  usePlugin: usePluginMock,
  useAgentModels: useAgentModelsMock,
  usePluginBrowsers: usePluginBrowsersMock,
  useRefreshPlugin: () => refreshPluginMock,
  importPluginResources: vi.fn(),
  submitPluginForm: vi.fn(),
}));

vi.mock("../../src/i18n/store", () => ({
  useI18n: () => ({ locale: "zh-CN" }),
}));

vi.mock("../../src/ui/message", () => ({
  useMessage: () => vi.fn(),
}));

vi.mock("../../src/ui/Tooltip", () => ({
  useTooltip: () => ({
    show: vi.fn(),
    hide: vi.fn(),
  }),
}));

vi.mock("../../src/ui/VirtualList", () => ({
  VirtualList: ({
    items,
    children,
  }: {
    items: Array<Record<string, unknown>>;
    children: (item: Record<string, unknown>, index: number) => ReactNode;
  }) => <div>{items.map((item, index) => <div key={String(item.value ?? index)}>{children(item, index)}</div>)}</div>,
}));

const DETECTED_BROWSERS: PluginBrowserOption[] = [
  { id: "chrome", name: "Google Chrome", path: "/Applications/Google Chrome.app", chromium: true },
  { id: "edge", name: "Microsoft Edge", path: "/Applications/Microsoft Edge.app", chromium: true },
];

function samplePlugin(overrides: Partial<PluginDescriptor> = {}): PluginDescriptor {
  return {
    id: "community.demo",
    name: "Demo Plugin",
    defaultName: "Demo Plugin",
    customName: null,
    enabled: true,
    enabledClients: ["cursor", "codex", "claude_code"],
    loginBrowser: null,
    version: "1.0.0",
    author: "tester",
    icon: "",
    kind: "opencode",
    source: "community",
    canUninstall: true,
    loadError: null,
    providers: [],
    resources: [],
    ...overrides,
  };
}

const SAMPLE_RESOURCE: PluginResourceDescriptor = {
  type: "account",
  displayName: "账号",
  add: [
    {
      type: "oauth2.authorization-code",
      id: "oauth",
      displayName: "网页登录",
      description: null,
      callback: null,
      fields: [],
    },
  ],
  import: null,
  canRefresh: false,
  canRemove: true,
  defaultMaxConcurrency: null,
  actions: [],
  resources: [],
};

describe("PluginProviderDetailView settings", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    pluginsUpdateSettingsMock.mockResolvedValue(undefined);
    refreshPluginMock.mockResolvedValue(undefined);
    usePluginBrowsersMock.mockReturnValue({ data: DETECTED_BROWSERS });
  });

  it("shows Codex sign-in directly and only asks for a selection once accounts exist", () => {
    const resource = {
      ...SAMPLE_RESOURCE, type: "chatgpt-plan", displayName: "ChatGPT 账号",
      add: [{ ...SAMPLE_RESOURCE.add[0], displayName: "使用 ChatGPT 继续" }],
    };
    const plugin = samplePlugin({
      id: "dev.crbyok.codex-plan", source: "builtin", kind: "native", resources: [resource],
    });
    usePluginMock.mockReturnValue({ data: plugin });
    const view = () => <MemoryRouter><PluginProviderDetailView
      fallbackPlugin={plugin}
      testingIds={new Set()}
      testResults={new Map()}
      onTestModel={vi.fn()}
      onTestModelsBatch={vi.fn()}
      onCancelModelsBatch={vi.fn()}
    /></MemoryRouter>;
    const { rerender } = render(view());
    expect(screen.getByRole("button", { name: "使用 ChatGPT 继续" })).toBeVisible();
    expect(screen.queryByText("请先登录 ChatGPT 并选择当前账号。")).toBeNull();
    expect(screen.queryByRole("button", { name: "当前 ChatGPT 账号" })).toBeNull();

    usePluginMock.mockReturnValue({ data: { ...plugin, resources: [{
      ...resource, resources: [{ id: "one", displayName: "One", state: { status: "ready" }, metrics: [], createdAtMs: 1 }],
    }] } });
    rerender(view());
    expect(screen.getByText("请先登录 ChatGPT 并选择当前账号。")).toBeVisible();
    expect(screen.getByRole("button", { name: "当前 ChatGPT 账号" })).toBeEnabled();
  });

  it("keeps Codex accounts manual and hides provider distribution controls", async () => {
    const plugin = samplePlugin({
      id: "dev.crbyok.codex-plan", source: "builtin", kind: "native", enabledClients: [],
      resources: [{
        ...SAMPLE_RESOURCE, type: "chatgpt-plan", canRefresh: true,
        resources: [
          { id: "primary", displayName: "Primary", preferred: true, state: { status: "ready" }, metrics: [], createdAtMs: 1 },
          { id: "other", displayName: "Other", state: { status: "ready" }, metrics: [], createdAtMs: 2 },
        ],
      }],
    });
    usePluginMock.mockReturnValue({ data: plugin });
    render(<MemoryRouter><PluginProviderDetailView
      fallbackPlugin={plugin}
      testingIds={new Set()}
      testResults={new Map()}
      onTestModel={vi.fn()}
      onTestModelsBatch={vi.fn()}
      onCancelModelsBatch={vi.fn()}
    /></MemoryRouter>);
    expect(screen.getByRole("button", { name: "当前账号" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "切换到此账号" })).toBeEnabled();
    expect(screen.queryByText("导出账号")).toBeNull();
    expect(pluginsUpdateResourceSettingsMock).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "当前 ChatGPT 账号" }));
    const options = await screen.findAllByRole("option");
    fireEvent.click(options[1]);
    await waitFor(() => expect(pluginsUpdateResourceSettingsMock).toHaveBeenCalledWith(
      "dev.crbyok.codex-plan", "chatgpt-plan", "other", { preferred: true },
    ));
    expect(screen.getByRole("tab", { name: "模型管理" })).toBeEnabled();
    fireEvent.click(screen.getByRole("tab", { name: "供应商设置" }));
    expect(screen.queryByText("开放给客户端")).toBeNull();
  });

  it.each([
    ["dev.crbyok.codex-plan", "app-server:codex:"],
    ["dev.crbyok.antigravity-acp", "acp:antigravity:"],
  ])("edits only the Cursor display list for %s", async (id, prefix) => {
    const plugin = samplePlugin({
      id, source: "builtin", kind: "native", cursorAcp: false, enabledClients: [],
      hiddenCursorModels: [prefix + "other-account", prefix + "b"],
      resources: id.endsWith("codex-plan") ? [{ ...SAMPLE_RESOURCE, type: "chatgpt-plan" }] : [],
    });
    const refetch = vi.fn();
    usePluginMock.mockReturnValue({ data: plugin });
    useAgentModelsMock.mockReturnValue({
      data: { items: [{ id: prefix + "a", name: "Alpha" }, { id: prefix + "b", name: "Beta" }] },
      refetch,
    });
    render(<MemoryRouter initialEntries={["/providers?tab=models"]}><PluginProviderDetailView
      fallbackPlugin={plugin} testingIds={new Set()} testResults={new Map()}
      onTestModel={vi.fn()} onTestModelsBatch={vi.fn()} onCancelModelsBatch={vi.fn()}
    /></MemoryRouter>);
    expect(screen.getByRole("tab", { name: "模型管理" })).toHaveAttribute("aria-selected", "true");
    expect(useAgentModelsMock).toHaveBeenCalledWith(id, true);
    expect(screen.queryByText("测试已启用")).toBeNull();
    expect(screen.queryByText("开放给客户端")).toBeNull();
    expect(screen.getByRole("button", { name: "Alpha" })).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByRole("button", { name: "Beta" })).toHaveAttribute("aria-pressed", "false");
    fireEvent.click(screen.getByRole("button", { name: "同步模型" }));
    expect(refetch).toHaveBeenCalledOnce();
    fireEvent.click(screen.getByRole("button", { name: /仅所选/ }));
    expect(screen.queryByRole("button", { name: "Beta" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: /全部 \(/ }));
    fireEvent.change(screen.getByLabelText("筛选模型名称"), { target: { value: "bet" } });
    expect(screen.queryByRole("button", { name: "Alpha" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Beta" }));
    await waitFor(() => expect(pluginsUpdateSettingsMock).toHaveBeenCalledWith(id, {
      hiddenCursorModels: [prefix + "other-account"],
    }));
    await waitFor(() => expect(screen.getByRole("button", { name: "全不选" })).toBeEnabled());
    fireEvent.click(screen.getByRole("button", { name: "全不选" }));
    await waitFor(() => expect(pluginsUpdateSettingsMock).toHaveBeenLastCalledWith(id, {
      hiddenCursorModels: [prefix + "other-account", prefix + "b", prefix + "a"],
    }));
    expect(pluginsUpdateResourceSettingsMock).not.toHaveBeenCalled();
  });

  it("saves per-plugin loginBrowser choices", async () => {
    const plugin = samplePlugin();
    usePluginMock.mockReturnValue({ data: plugin });

    render(
      <MemoryRouter><PluginProviderDetailView
        fallbackPlugin={plugin}
        testingIds={new Set()}
        testResults={new Map()}
        onTestModel={vi.fn()}
        onTestModelsBatch={vi.fn()}
        onCancelModelsBatch={vi.fn()}
      /></MemoryRouter>,
    );
    fireEvent.click(screen.getByRole("tab",{name:"供应商设置"}));

    const browserTrigger = screen.getByRole("button", { name: "登录浏览器" });
    fireEvent.click(browserTrigger);
    fireEvent.click(screen.getByRole("option", { name: "Microsoft Edge" }));

    await waitFor(() => {
      expect(pluginsUpdateSettingsMock).toHaveBeenCalledWith("community.demo", {
        loginBrowser: "/Applications/Microsoft Edge.app",
      });
    });

    fireEvent.click(browserTrigger);
    fireEvent.click(screen.getByRole("option", { name: "自定义浏览器路径…" }));
    const pathInput = screen.getByPlaceholderText("输入浏览器应用或可执行文件路径");
    fireEvent.change(pathInput, { target: { value: "/custom/browser" } });
    fireEvent.click(screen.getByRole("button", { name: "保存路径" }));

    await waitFor(() => {
      expect(pluginsUpdateSettingsMock).toHaveBeenCalledWith("community.demo", {
        loginBrowser: "/custom/browser",
      });
    });
  });

  it("saves per-plugin enabledClients choices", async () => {
    const plugin = samplePlugin();
    usePluginMock.mockReturnValue({ data: plugin });

    render(
      <MemoryRouter><PluginProviderDetailView
        fallbackPlugin={plugin}
        testingIds={new Set()}
        testResults={new Map()}
        onTestModel={vi.fn()}
        onTestModelsBatch={vi.fn()}
        onCancelModelsBatch={vi.fn()}
      /></MemoryRouter>,
    );
    fireEvent.click(screen.getByRole("tab",{name:"供应商设置"}));

    fireEvent.click(screen.getByRole("button", { name: "Codex" }));

    await waitFor(() => {
      expect(pluginsUpdateSettingsMock).toHaveBeenCalledWith("community.demo", {
        enabledClients: ["cursor", "claude_code"],
      });
    });
  });
});

describe("AccountAddDrawer login browser dispatch", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    pluginsOAuthBeginMock.mockResolvedValue({
      sessionId: "sess-1",
      userCode: null,
      verificationUrl: "https://auth.example.com/login",
      verificationUrlComplete: null,
      instructions: null,
      inputMode: null,
      expiresAtMs: Date.now() + 60_000,
      pollIntervalMs: 60_000,
    });
    pluginsOpenUrlMock.mockResolvedValue(undefined);
    openExternalUrlMock.mockResolvedValue(undefined);
  });

  it("sends only the chosen CR BYOK registration ID when reauthorizing ChatGPT", async () => {
    const resource: PluginResourceDescriptor = {
      ...SAMPLE_RESOURCE,
      type: "chatgpt-plan",
      add: [{ ...SAMPLE_RESOURCE.add[0], id: "chatgpt-plan", displayName: "Continue with ChatGPT" }],
      resources: [{ id: "saved", displayName: "Team 123", state: { status: "ready" }, metrics: [], createdAtMs: 1 }],
    };
    render(<AccountAddDrawer pluginId="dev.crbyok.codex-plan" resource={resource} onClose={vi.fn()} />);
    fireEvent.click(screen.getByLabelText("ChatGPT 授权账号"));
    fireEvent.click(await screen.findByText(/ 123$/));
    fireEvent.click(screen.getByRole("button", { name: "Continue with ChatGPT" }));
    await waitFor(() => expect(pluginsOAuthBeginMock).toHaveBeenCalledWith(
      "dev.crbyok.codex-plan", "chatgpt-plan", "chatgpt-plan", { values: { resourceId: "saved" } },
    ));
  });

  it("opens login URL via pluginsOpenUrl when a specific browser is configured", async () => {
    render(
      <AccountAddDrawer
        pluginId="community.demo"
        loginBrowser="/Applications/Microsoft Edge.app"
        resource={SAMPLE_RESOURCE}
        onClose={vi.fn()}
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: "开始登录" }));

    await waitFor(() => {
      expect(pluginsOpenUrlMock).toHaveBeenCalledWith("community.demo", {
        url: "https://auth.example.com/login",
      });
    });
    expect(openExternalUrlMock).not.toHaveBeenCalled();
  });

  it("skips auto-opening any browser when loginBrowser is set to none", async () => {
    render(
      <AccountAddDrawer
        pluginId="community.demo"
        loginBrowser="none"
        resource={SAMPLE_RESOURCE}
        onClose={vi.fn()}
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: "开始登录" }));

    await waitFor(() => {
      expect(screen.getByText(/已设为不自动打开浏览器/)).toBeInTheDocument();
    });
    expect(pluginsOpenUrlMock).not.toHaveBeenCalled();
    expect(openExternalUrlMock).not.toHaveBeenCalled();
  });

  it("falls back to openExternalUrl when loginBrowser is default", async () => {
    render(
      <AccountAddDrawer
        pluginId="community.demo"
        loginBrowser={null}
        resource={SAMPLE_RESOURCE}
        onClose={vi.fn()}
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: "开始登录" }));

    await waitFor(() => {
      expect(openExternalUrlMock).toHaveBeenCalledWith("https://auth.example.com/login");
    });
    expect(pluginsOpenUrlMock).not.toHaveBeenCalled();
  });
});
