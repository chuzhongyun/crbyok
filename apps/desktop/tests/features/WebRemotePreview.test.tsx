import { MemoryRouter } from "react-router-dom";
import { fireEvent, render, screen, within } from "@testing-library/react";
import type { VirtualPageSection } from "../../src/shell/layout/VirtualPage";
import { expect, it, vi } from "vitest";
import { RemoteControlPage } from "../../src/features/remote/RemoteControlPage";

const updateMobile = vi.fn();
vi.mock("../../src/api/remote", () => ({
  useStartRemotePairing: () => ({}),
  useCancelRemotePairing: () => ({}),
  useApproveRemotePairing: () => ({}),
  useRejectRemotePairing: () => ({}),
  useRemoveRemoteDevice: () => ({}),
  useRemoteStatus: () => ({ data: { running: false, relays: [], clients: [], devices: [], pending_actions: [] } }),
  useRemoteSettings: () => ({
    data: { enabled: false, device_name: "Test", relay_mode: "auto", direct_udp_port: 47200 },
  }),
  useUpdateRemoteSettings: () => ({ mutateAsync: updateMobile }),
  useWebRemote: () => {
    throw new Error("The preview must not start Web polling");
  },
}));
vi.mock("../../src/ui/message", () => ({ useMessage: () => vi.fn() }));
vi.mock("../../src/features/remote/useNotificationCard", () => ({ useNotificationCard: () => null }));
vi.mock("../../src/shell/PageActions", () => ({
  PageActions: ({ children }: { children: React.ReactNode }) => <>{children}</>,
}));
vi.mock("../../src/shell/layout/PageContent", () => ({
  PageContent: ({ sections }: { sections: VirtualPageSection[] }) => (
    <>
      {sections.map(({ key, content }) => (
        <section key={key} aria-label={key}>
          {content}
        </section>
      ))}
    </>
  ),
}));

it("keeps the browser preview inactive without blocking mobile controls", () => {
  render(
    <MemoryRouter>
      <RemoteControlPage />
    </MemoryRouter>,
  );
  const card = screen.getByText("Web 浏览器").parentElement!;
  expect(within(card).getByText("Web 浏览器")).toBeVisible();
  expect(within(card).getByText("测试版")).toBeVisible();
  fireEvent.click(within(card).getByText("Web 远控暂未开放"));
  fireEvent.keyDown(window, { key: "Escape" });
  expect(within(card).getByText("Web 远控暂未开放")).toBeVisible();
  expect(card.querySelector("a, button, input, [tabindex], [contenteditable]")).toBeNull();
  expect(screen.queryByText("本机设备指纹（Ed25519）")).toBeNull();
  fireEvent.click(screen.getByRole("tab", { name: "网络与中继" }));
  expect(screen.getByText("本机设备指纹（Ed25519）")).toBeVisible();
  fireEvent.click(screen.getByRole("tab", { name: "操作记录" }));
  expect(screen.getByText("暂无手机端操作记录。")).toBeVisible();
  expect(updateMobile).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("switch", { name: "开启手机远控" }));
  expect(updateMobile).toHaveBeenCalledWith(expect.objectContaining({ enabled: true }));
});
