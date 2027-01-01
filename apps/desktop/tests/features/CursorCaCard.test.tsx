import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { CursorHarnessStatus } from "../../src/api/generated";
import { CursorCaCard } from "../../src/features/harnesses/cursor/CursorCaCard";

const mocks = vi.hoisted(() => ({
  harnessCursorReinstallCa: vi.fn(),
  harnessLinuxCaStatus: vi.fn(),
  message: vi.fn(),
}));

vi.mock("../../src/api/client", () => ({
  controlApi: {
    harnessCursorReinstallCa: mocks.harnessCursorReinstallCa,
    harnessLinuxCaStatus: mocks.harnessLinuxCaStatus,
    harnessLinuxCaRemove: vi.fn(),
  },
  copyTextToClipboard: vi.fn().mockResolvedValue(undefined),
}));

vi.mock("../../src/ui/message", () => ({
  useMessage: () => mocks.message,
}));

const readyStatus: CursorHarnessStatus = {
  platform: "macos",
  cursor_version: "3.33.30",
  compatibility: "in_range",
  ca: "ready",
  configured_models: 1,
  enabled_models: 1,
  integration: "enabled",
  settings_applied: true,
  auto_update_enabled: false,
  official_models: "show_all",
  http2_preferred: true,
  http1_fallback: false,
  agent_busy: false,
  proxy_url: "http://127.0.0.1:8787",
  ca_install_command: "sudo security add-trusted-cert -d -r trustRoot -p ssl -k /Library/Keychains/System.keychain '/tmp/ca.crt'",
  cursor_running: true,
  public_tab_outage_count: 0,
};

beforeEach(() => {
  mocks.harnessCursorReinstallCa.mockReset();
  mocks.harnessLinuxCaStatus.mockReset();
  mocks.message.mockReset();
});

afterEach(() => {
  cleanup();
});

describe("CursorCaCard CA reinstall", () => {
  it("reinstalls CA trust by default and supports optional certificate regeneration", async () => {
    mocks.harnessCursorReinstallCa.mockResolvedValue(readyStatus);
    const onRefresh = vi.fn().mockResolvedValue(undefined);

    render(
      <CursorCaCard
        status={readyStatus}
        busy={false}
        onRefresh={onRefresh}
      />,
    );

    const openBtn = await screen.findByRole("button", { name: "重新安装 CA" });
    await waitFor(() => expect(openBtn).not.toBeDisabled());
    fireEvent.click(openBtn);

    fireEvent.click(screen.getByRole("button", { name: "重新安装" }));

    await waitFor(() => {
      expect(mocks.harnessCursorReinstallCa).toHaveBeenCalledWith({ regenerate: false });
    });
    expect(onRefresh).toHaveBeenCalled();
    expect(mocks.message).toHaveBeenCalledWith("本地 CA 已重新安装并信任");

    // Reopen and opt into regenerating a new CA certificate.
    fireEvent.click(openBtn);
    fireEvent.click(screen.getByLabelText("重新生成新证书（轮换 CA 密钥，完成后需重启 Cursor）"));
    fireEvent.click(screen.getByRole("button", { name: "重新安装" }));

    await waitFor(() => {
      expect(mocks.harnessCursorReinstallCa).toHaveBeenCalledWith({ regenerate: true });
    });
    expect(mocks.message).toHaveBeenCalledWith("本地 CA 已重新生成并安装信任，请重启 Cursor 使新证书生效。");
  });

  it("shows manual CA command fallback when system trust prompt does not complete", async () => {
    mocks.harnessCursorReinstallCa.mockResolvedValue({
      ...readyStatus,
      ca: "untrusted",
    });
    const onRefresh = vi.fn().mockResolvedValue(undefined);

    render(
      <CursorCaCard
        status={{ ...readyStatus, ca: "invalid" }}
        busy={false}
        onRefresh={onRefresh}
      />,
    );

    const openBtn = await screen.findByRole("button", { name: "重新安装 CA" });
    await waitFor(() => expect(openBtn).not.toBeDisabled());
    fireEvent.click(openBtn);
    fireEvent.click(screen.getByRole("button", { name: "重新安装" }));

    expect(await screen.findByText("手动安装本地 CA")).toBeInTheDocument();
    expect(screen.getByText(/security add-trusted-cert/)).toBeInTheDocument();

    // Retry from manual dialog must not force regeneration again.
    fireEvent.click(screen.getByRole("button", { name: "重试系统授权" }));
    await waitFor(() => {
      expect(mocks.harnessCursorReinstallCa).toHaveBeenLastCalledWith({ regenerate: false });
    });
  });
});
