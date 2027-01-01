import { TooltipProvider } from "../../src/ui/Tooltip";
import { cleanup, render, screen } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { CursorHarnessStatus } from "../../src/api/generated";

let mockCursorHarness: CursorHarnessStatus | undefined;

vi.mock("../../src/features/models/DiscoveryMonitor", () => ({ default: () => null }));

vi.mock("../../src/shell/ConnectionProvider", () => ({
  useConnection: () => ({ instanceId: "test", kind: "ready", secondary: true, background: true }),
}));

vi.mock("../../src/api/sidebarClients", () => ({
  useSidebarClients: () => ({isPending: false, isError: false, data: {pending: false, items: [{client: "cursor", visible: true}]}}),
}));

vi.mock("../../src/app/preferences", async (importOriginal) => ({
  ...await importOriginal<typeof import("../../src/app/preferences")>(),
  useCursorDisplayName: () => "Cursor",
  useUpdateMode: () => "off",
}));

vi.mock("../../src/app/updateStore", () => ({
  useUpdateStore: () => ({
    availableVersion: null,
    downloadedVersion: null,
    downloadedBytes: 0,
    totalBytes: null,
    lastCheckedAt: null,
    checking: false,
    downloading: false,
    installing: false,
  }),
}));

vi.mock("../../src/api/harness", () => ({
  useCursorHarness: () => ({ data: mockCursorHarness }),
  useClaudeCodeHarness: () => ({ data: undefined }),
  useClaudeDesktopHarness: () => ({ data: undefined }),
  useCodexHarness: () => ({ data: undefined }),
}));

vi.mock("../../src/api/remote", () => ({
  useRemoteStatus: () => ({ data: undefined }),
}));

vi.mock("../../src/api/overview", () => ({
  useRefreshAll: () => vi.fn(async () => {}),
}));

vi.mock("../../src/api/plugins", () => ({
  usePluginRuntime: () => ({ data: undefined }),
  usePluginRegistrySettings: () => ({ data: undefined }),
  usePluginRegistryCatalog: () => ({ data: undefined }),
}));

vi.mock("../../src/shell/notices/state", () => ({
  noticeKey: (kind: string, id: string) => `${kind}:${id}`,
  useNoticesState: () => ({
    sidebarAnnouncements: [],
    sidebarPromotions: [],
    activeCard: null,
    dismissCandidate: null,
    dismissReason: "",
    readMap: {},
    activeModal: null,
    openCard: vi.fn(),
    closeCard: vi.fn(),
    openDismiss: vi.fn(),
    closeDismiss: vi.fn(),
    confirmDismiss: vi.fn(),
    setDismissReason: vi.fn(),
    performAction: vi.fn(),
    acknowledgeModal: vi.fn(),
    dismissModalPermanently: vi.fn(),
  }),
}));

vi.mock("../../src/ui/message", () => ({
  useMessage: () => vi.fn(),
}));

import { AppLayout } from "../../src/shell/AppLayout";

function buildStatus(overrides: Partial<CursorHarnessStatus> = {}): CursorHarnessStatus {
  return {
    platform: "macos",
    cursor_version: "3.34.8",
    compatibility: "in_range",
    compatibility_min_version: "3.27.0",
    compatibility_max_version: "3.34.19",
    ca: "ready",
    configured_models: 1,
    enabled_models: 1,
    integration: "enabled",
    settings_applied: true,
    auto_update_enabled: true,
    official_models: "show_all",
    http2_preferred: true,
    http1_fallback: false,
    last_agent_http_version: null,
    agent_busy: false,
    molten_relay_enabled: false,
    molten_relay_configured: false,
    molten_relay_state: "disabled",
    proxy_url: "http://127.0.0.1:54321",
    ca_install_command: null,
    public_tab_outage_count: 0,
    ...overrides,
  };
}

describe("AppLayout Cursor Molten relay indicator", () => {
  beforeEach(() => {
    mockCursorHarness = undefined;
  });

  afterEach(() => {
    cleanup();
  });

  it("shows corner red dot on Cursor nav item only when unconfigured or outdated", async () => {
    mockCursorHarness = buildStatus({
      molten_relay_configured: false,
      molten_relay_enabled: false,
      molten_relay_state: "disabled",
    });
    const { rerender } = render(
      <MemoryRouter>
        <TooltipProvider><AppLayout /></TooltipProvider>
      </MemoryRouter>,
    );

    const cursorLink = await screen.findByRole("link", { name: /Cursor/ });
    expect(cursorLink.querySelector("[data-molten-relay-indicator]")).not.toBeNull();

    // Once user explicitly keeps it off, red dot disappears.
    mockCursorHarness = buildStatus({
      molten_relay_configured: true,
      molten_relay_enabled: false,
      molten_relay_state: "disabled",
    });
    rerender(
      <MemoryRouter>
        <TooltipProvider><AppLayout /></TooltipProvider>
      </MemoryRouter>,
    );
    expect(cursorLink.querySelector("[data-molten-relay-indicator]")).toBeNull();

    // Native support or missing Molten never shows a red dot even if unconfigured.
    mockCursorHarness = buildStatus({
      molten_relay_configured: false,
      molten_relay_enabled: false,
      molten_relay_state: "native_supported",
    });
    rerender(
      <MemoryRouter>
        <TooltipProvider><AppLayout /></TooltipProvider>
      </MemoryRouter>,
    );
    expect(cursorLink.querySelector("[data-molten-relay-indicator]")).toBeNull();

    mockCursorHarness = buildStatus({
      molten_relay_configured: false,
      molten_relay_enabled: false,
      molten_relay_state: "not_installed",
    });
    rerender(
      <MemoryRouter>
        <TooltipProvider><AppLayout /></TooltipProvider>
      </MemoryRouter>,
    );
    expect(cursorLink.querySelector("[data-molten-relay-indicator]")).toBeNull();

    // Outdated patch after Cursor auto-update shows the red dot again.
    mockCursorHarness = buildStatus({
      molten_relay_configured: true,
      molten_relay_enabled: true,
      molten_relay_state: "outdated",
    });
    rerender(
      <MemoryRouter>
        <TooltipProvider><AppLayout /></TooltipProvider>
      </MemoryRouter>,
    );
    expect(cursorLink.querySelector("[data-molten-relay-indicator]")).not.toBeNull();

    // Applied patch clears the red dot.
    mockCursorHarness = buildStatus({
      molten_relay_configured: true,
      molten_relay_enabled: true,
      molten_relay_state: "applied",
    });
    rerender(
      <MemoryRouter>
        <TooltipProvider><AppLayout /></TooltipProvider>
      </MemoryRouter>,
    );
    expect(cursorLink.querySelector("[data-molten-relay-indicator]")).toBeNull();
  });
});
