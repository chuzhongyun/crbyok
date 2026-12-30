import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { controlApi } from "../../src/api/client";
import * as clientApi from "../../src/api/client";
import type { RemoteControlSettings } from "../../src/api/generated";
import { ApiScopeProvider } from "../../src/app/ApiScope";
import { WebRemoteCard } from "../../src/features/remote/WebRemoteCard";
import { WebPermissionsDialog } from "../../src/features/remote/WebPermissionsDialog";

function renderCard(
  mode: RemoteControlSettings["relay_mode"],
  origin: string | null,
  bound = Boolean(origin),
  pending = false,
) {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  vi.spyOn(controlApi, "remoteWebStatus").mockResolvedValue({
    enabled: pending,
    origin,
    login: "",
    first_computer: false,
    revocation_pending: false,
    binding: bound
      ? {
          id: "id",
          label: "Test",
          policy_version: 1,
          state: pending ? "active" : "paused",
          grant: {
            roots: ["/one"],
            messages: false,
            approvals: false,
            review: false,
          },
        }
      : null,
    gateway_online: pending,
    cursor_connected: false,
    ready: false,
    workspaces: [],
    connections: [],
    browser_requests: pending ? [{
      id: "request", name: "Test", generation: 5, code: "230015", expires_ms: Date.now() + 90000,
    }] : [],
    browser_grants: [],
  });
  const enable = vi
    .spyOn(controlApi, "remoteWebSettings")
    .mockResolvedValue(undefined);
  render(
    <QueryClientProvider client={client}>
      <ApiScopeProvider instanceId="web-test">
        <WebRemoteCard
          settings={{
            enabled: true,
            relay_mode: mode,
            exposed_clients: ["cursor"],
            device_name: "Fixture",
            lan_discovery: false,
            direct_udp_port: 0,
            custom_relay_url: "",
            public_address: "",
          }}
        />
      </ApiScopeProvider>
    </QueryClientProvider>,
  );
  return enable;
}

it("opens the platform and desktop login in the system browser without enabling remote access", async () => {
  const origin = "https://remote.cznova.com";
  const url = origin + "/realms/crbyok/protocol/openid-connect/auth?client_id=desktop";
  const open = vi.spyOn(clientApi, "openExternalUrl").mockResolvedValue(undefined);
  const login = vi.spyOn(controlApi, "remoteWebLogin").mockResolvedValue({ url });
  const enable = renderCard("auto", origin, false);
  const site = await screen.findByRole("link", { name: origin });
  expect(login).not.toHaveBeenCalled();
  expect(open).not.toHaveBeenCalled();
  fireEvent.click(site);
  expect(open).toHaveBeenCalledWith(origin + "/");
  fireEvent.click(screen.getByRole("button", { name: "登录并绑定电脑" }));
  await waitFor(() => expect(open).toHaveBeenLastCalledWith(url));
  expect(login).toHaveBeenCalledTimes(1);
  expect(enable).not.toHaveBeenCalled();
});

it("keeps login disabled in direct-only mode even with an official platform", async () => {
  renderCard("direct_only", "https://remote.cznova.com", false);
  await screen.findByRole("link");
  expect(screen.getByRole("button", { name: "登录并绑定电脑" })).toBeDisabled();
});

it("keeps direct-only policy and cannot activate an undeployed platform", async () => {
  const enable = renderCard("direct_only", null);
  expect(await screen.findByText(/仅直连模式下/)).toBeInTheDocument();
  expect(screen.getByRole("switch")).toBeDisabled();
  expect(enable).not.toHaveBeenCalled();
});

it("requires separate consent when a custom mobile relay is configured", async () => {
  const enable = renderCard("custom", "https://127.0.0.1:4433");
  await screen.findByRole("link");
  fireEvent.click(screen.getByRole("switch"));
  expect(screen.getByText(/手机保留自定义中继/)).toBeInTheDocument();
  expect(enable).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "同意并开启" }));
  await waitFor(() =>
    expect(enable).toHaveBeenCalledWith({ enabled: true, consent: true }),
  );
});

it("requires account-wide consent and a live workspace and defaults to read-only", () => {
  const decide = vi.fn();
  render(
    <WebPermissionsDialog
      busy={false}
      workspaces={["/one", "/two"]}
      decide={decide}
    />,
  );
  const allow = screen.getByRole("button", { name: "确认" });
  expect(allow).toBeDisabled();
  fireEvent.click(screen.getByRole("checkbox", { name: "/one" }));
  expect(allow).toBeDisabled();
  fireEvent.click(screen.getByRole("checkbox", { name: /此权限适用于/ }));
  fireEvent.click(allow);
  expect(decide).toHaveBeenCalledWith({
    roots: ["/one"],
    messages: false,
    review: false,
    approvals: false,
  });
});

it("requires explicit confirmation before starting a trusted computer reset", async () => {
  const reset = vi.spyOn(controlApi, "remoteWebReset");
  renderCard("custom", "https://127.0.0.1:4433");
  fireEvent.click(await screen.findByRole("button", { name: "重置远控身份" }));
  expect(screen.getByRole("button", { name: "验证并重置" })).toBeVisible();
  fireEvent.click(screen.getByRole("button", { name: "取消" }));
  expect(reset).not.toHaveBeenCalled();
});

it("requires the matching browser code and discards typed approval on blur", async () => {
  const decide = vi.spyOn(controlApi, "remoteWebDecide").mockResolvedValue(undefined);
  const focus = vi.spyOn(document, "hasFocus").mockReturnValue(true);
  try {
    renderCard("auto", "https://remote.cznova.com", true, true);
    const allow = await screen.findByRole("button", { name: "仅允许此电脑" });
    const input = screen.getByLabelText("输入浏览器上的六位核对码");
    fireEvent.change(input, { target: {value: "000000"} });
    expect(allow).toBeDisabled();
    fireEvent.change(input, { target: {value: "230015"} });
    expect(allow).toBeEnabled();
    fireEvent.blur(window);
    expect(allow).toBeDisabled();
    expect(decide).not.toHaveBeenCalled();
    fireEvent.change(input, { target: {value: "230015"} });
    fireEvent.click(allow);
    await waitFor(() => expect(decide).toHaveBeenCalledWith({
      id: "request", code: "230015", generation: 5, approve: true,
    }));
  } finally {
    focus.mockRestore();
  }
});
