import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import { ApiScopeProvider } from "../../src/app/ApiScope";
import { AppLifecycleSettingsCard } from "../../src/features/settings/AppLifecycleSettingsCard";

const mocks = vi.hoisted(() => ({ read: vi.fn(), write: vi.fn() }));
vi.mock("../../src/api/client", () => ({ controlApi: { settingsDesktopGet: mocks.read } }));
vi.mock("../../src/app/native/appLifecycle", () => ({
  hasDockVisibilitySetting: () => true,
  hasNativeAppLifecycle: () => true,
  readAutostart: async () => false,
  writeDockIconMode: mocks.write,
}));

beforeEach(() => {
  vi.resetAllMocks();
  mocks.read.mockResolvedValue({ silent_start: false, dock_icon_mode: "never" });
});

function renderCard() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(
    <QueryClientProvider client={client}>
      <ApiScopeProvider instanceId="test"><AppLifecycleSettingsCard /></ApiScopeProvider>
    </QueryClientProvider>,
  );
}

it("does not show Always while loading or after a failed read, and retries the saved mode", async () => {
  mocks.read.mockRejectedValueOnce(new Error("offline"));
  renderCard();
  expect(screen.queryByText("始终显示")).toBeNull();
  const retry = await screen.findByRole("button", { name: "重试" });
  expect(screen.queryByText("始终显示")).toBeNull();
  fireEvent.click(retry);
  await screen.findByText("始终隐藏");
  expect(mocks.write).not.toHaveBeenCalled();
});

it("shows Always only after the native Dock change succeeds", async () => {
  mocks.write.mockRejectedValueOnce(new Error("native error")).mockResolvedValueOnce(undefined);
  renderCard();
  await screen.findByText("始终隐藏");
  const select = screen.getByRole("button", { name: "在 Dock 栏显示" });
  const chooseAlways = () => {
    fireEvent.click(select);
    fireEvent.keyDown(select, { key: "ArrowDown" });
    fireEvent.keyDown(select, { key: "Enter" });
  };
  chooseAlways();
  await waitFor(() => expect(mocks.write).toHaveBeenCalledOnce());
  await waitFor(() => expect(select).toBeEnabled());
  expect(select).toHaveTextContent("始终隐藏");
  chooseAlways();
  await waitFor(() => expect(select).toHaveTextContent("始终显示"));
  expect(mocks.write.mock.calls.map(([mode]) => mode)).toEqual(["always", "always"]);
});
