import { TooltipProvider } from "../../src/ui/Tooltip";
import { cleanup, render, screen } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { UpdateMode } from "../../src/app/preferences";

let mockUpdateMode: UpdateMode = "auto";
let mockAvailableVersion: string | null = null;

vi.mock("../../src/shell/ConnectionProvider", () => ({
  useConnection: () => ({ instanceId: "test", kind: "ready", secondary: true, background: true }),
}));

vi.mock("../../src/api/sidebarClients", () => ({
  useSidebarClients: () => ({isPending: false, isError: false, data: {pending: false, items: [{client: "cursor", visible: true}]}}),
}));

vi.mock("../../src/app/preferences", async (importOriginal) => ({
  ...await importOriginal<typeof import("../../src/app/preferences")>(),
  useCursorDisplayName: () => "Cursor",
  useUpdateMode: () => mockUpdateMode,
}));

vi.mock("../../src/app/updateStore", () => ({
  useUpdateStore: () => ({
    availableVersion: mockAvailableVersion,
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
  useCursorHarness: () => ({ data: undefined }),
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

describe("AppLayout settings update indicator", () => {
  beforeEach(() => {
    mockUpdateMode = "auto";
    mockAvailableVersion = null;
  });

  afterEach(() => {
    cleanup();
  });

  it("shows top-right indicator dot on Settings link only when auto update finds an update", () => {
    mockUpdateMode = "auto";
    mockAvailableVersion = "2.0.6";
    const { rerender } = render(
      <MemoryRouter>
        <TooltipProvider><AppLayout /></TooltipProvider>
      </MemoryRouter>,
    );

    const settingsLink = screen.getByRole("link", { name: "设置" });
    expect(settingsLink.querySelector("[data-update-indicator]")).not.toBeNull();

    mockAvailableVersion = null;
    rerender(
      <MemoryRouter>
        <TooltipProvider><AppLayout /></TooltipProvider>
      </MemoryRouter>,
    );
    expect(settingsLink.querySelector("[data-update-indicator]")).toBeNull();

    mockUpdateMode = "manual";
    mockAvailableVersion = "2.0.6";
    rerender(
      <MemoryRouter>
        <TooltipProvider><AppLayout /></TooltipProvider>
      </MemoryRouter>,
    );
    expect(settingsLink.querySelector("[data-update-indicator]")).toBeNull();

    mockUpdateMode = "off";
    rerender(
      <MemoryRouter>
        <TooltipProvider><AppLayout /></TooltipProvider>
      </MemoryRouter>,
    );
    expect(settingsLink.querySelector("[data-update-indicator]")).toBeNull();
  });
});
