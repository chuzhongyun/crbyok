import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { StoragePage } from "../../src/features/storage/StoragePage";

type Retention = { enabled: boolean; retention_days: number };

const mocks = vi.hoisted(() => ({
  retention: undefined as { enabled: boolean; retention_days: number } | undefined,
  updateRetention: vi.fn(),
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
    useStorageRetention: () => ({ data: mocks.retention }),
    useStorageStatistics: query(undefined),
    useUpdateStorageQuota: mutation,
    useUpdateStorageRetention: () => ({ mutateAsync: mocks.updateRetention, isPending: false }),
  };
});

// The real page content is virtualized, which jsdom cannot measure.
vi.mock("../../src/shell/layout/PageContent", () => ({
  PageContent: ({ sections }: { sections: Array<{ key: string; content: ReactNode }> }) => (
    <div>
      {sections.map((section) => (
        <section key={section.key}>{section.content}</section>
      ))}
    </div>
  ),
}));

vi.mock("../../src/ui/message", () => ({ useMessage: () => vi.fn() }));

function setRetention(value: Retention | undefined) {
  mocks.retention = value;
}

beforeEach(() => {
  mocks.updateRetention.mockReset().mockResolvedValue(undefined);
});

afterEach(() => {
  cleanup();
  setRetention(undefined);
});

describe("storage auto-cleanup default", () => {
  it("shows auto cleanup as off before the setting has loaded", () => {
    render(<StoragePage />);

    const toggle = screen.getByRole("switch", { name: "自动清理过期对话" });
    expect(toggle).toHaveAttribute("aria-checked", "false");
    expect(toggle).toBeDisabled();
  });

  it("keeps auto cleanup off for a fresh install and requires confirmation before enabling", async () => {
    setRetention({ enabled: false, retention_days: 90 });
    render(<StoragePage />);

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
    setRetention({ enabled: true, retention_days: 30 });
    render(<StoragePage />);

    expect(screen.getByRole("switch", { name: "自动清理过期对话" })).toHaveAttribute("aria-checked", "true");
    expect(screen.getByText("未置顶对话保留天数")).toBeInTheDocument();
  });
});
