import { cleanup, render, screen } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { UpdateMode } from "../../src/app/preferences";

let mockUpdateMode: UpdateMode = "auto";
let mockAvailableVersion: string | null = null;

vi.mock("../../src/app/preferences", () => ({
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
  useCodexHarness: () => ({ data: undefined }),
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
        <AppLayout />
      </MemoryRouter>,
    );

    const settingsLink = screen.getByRole("link", { name: "系统设置" });
    expect(settingsLink.querySelector("[data-update-indicator]")).not.toBeNull();

    mockAvailableVersion = null;
    rerender(
      <MemoryRouter>
        <AppLayout />
      </MemoryRouter>,
    );
    expect(settingsLink.querySelector("[data-update-indicator]")).toBeNull();

    mockUpdateMode = "manual";
    mockAvailableVersion = "2.0.6";
    rerender(
      <MemoryRouter>
        <AppLayout />
      </MemoryRouter>,
    );
    expect(settingsLink.querySelector("[data-update-indicator]")).toBeNull();

    mockUpdateMode = "off";
    rerender(
      <MemoryRouter>
        <AppLayout />
      </MemoryRouter>,
    );
    expect(settingsLink.querySelector("[data-update-indicator]")).toBeNull();
  });
});
