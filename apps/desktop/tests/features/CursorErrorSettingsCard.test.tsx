import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { CursorErrorSettingsCard } from "../../src/features/harnesses/cursor/CursorErrorSettingsCard";

const mocks = vi.hoisted(() => ({
  data: undefined as { localize_enabled: boolean; interface_locale: "zh-CN" | "en-US" | "pt-BR" } | undefined,
  isPending: false,
  mutateAsync: vi.fn(),
  message: vi.fn(),
}));

vi.mock("../../src/api/settings", () => ({
  useCursorErrorSettings: () => ({
    data: mocks.data,
    isPending: mocks.isPending,
  }),
  useUpdateCursorErrorSettings: () => ({
    mutateAsync: mocks.mutateAsync,
    isPending: false,
  }),
}));

vi.mock("../../src/ui/message", () => ({
  useMessage: () => mocks.message,
}));

describe("CursorErrorSettingsCard", () => {
  beforeEach(() => {
    mocks.data = { localize_enabled: true, interface_locale: "zh-CN" };
    mocks.isPending = false;
    mocks.mutateAsync.mockReset().mockResolvedValue({ localize_enabled: false, interface_locale: "zh-CN" });
    mocks.message.mockReset();
  });

  it("defaults to enabled and persists toggle updates without clobbering interface_locale", async () => {
    render(<CursorErrorSettingsCard />);

    const toggle = screen.getByRole("switch", { name: "本地化 Cursor 错误提示" });
    expect(toggle).toHaveAttribute("aria-checked", "true");

    fireEvent.click(toggle);

    await waitFor(() => {
      expect(mocks.mutateAsync).toHaveBeenCalledWith({ localize_enabled: false });
    });
    expect(mocks.message).toHaveBeenCalledWith("已关闭本地化 Cursor 错误提示");
  });

  it("reflects disabled state and re-enables cleanly", async () => {
    mocks.data = { localize_enabled: false, interface_locale: "pt-BR" };
    mocks.mutateAsync.mockResolvedValue({ localize_enabled: true, interface_locale: "pt-BR" });

    render(<CursorErrorSettingsCard />);

    const toggle = screen.getByRole("switch", { name: "本地化 Cursor 错误提示" });
    expect(toggle).toHaveAttribute("aria-checked", "false");

    fireEvent.click(toggle);

    await waitFor(() => {
      expect(mocks.mutateAsync).toHaveBeenCalledWith({ localize_enabled: true });
    });
    expect(mocks.message).toHaveBeenCalledWith("已开启本地化 Cursor 错误提示");
  });
});
