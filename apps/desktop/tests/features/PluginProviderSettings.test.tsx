import {MemoryRouter} from "react-router-dom";
import type { ReactNode } from "react";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { PluginBrowserOption, PluginDescriptor, PluginResourceDescriptor } from "../../src/api/generated";
import { PluginProviderDetailView } from "../../src/features/providers/PluginProviderDetailView";
import { AccountAddDrawer } from "../../src/features/providers/accounts/AccountAddDrawer";

const {
  pluginsUpdateSettingsMock,
  pluginsOAuthBeginMock,
  pluginsOpenUrlMock,
  openExternalUrlMock,
  refreshPluginMock,
  usePluginMock,
  usePluginBrowsersMock,
} = vi.hoisted(() => ({
  pluginsUpdateSettingsMock: vi.fn(),
  pluginsOAuthBeginMock: vi.fn(),
  pluginsOpenUrlMock: vi.fn(),
  openExternalUrlMock: vi.fn(),
  refreshPluginMock: vi.fn(),
  usePluginMock: vi.fn(),
  usePluginBrowsersMock: vi.fn(),
}));

vi.mock("../../src/api/client", () => ({
  controlApi: {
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
