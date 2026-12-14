import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiScopeProvider } from "../../src/app/ApiScope";
import { CursorAutoUpdateRow } from "../../src/features/harnesses/cursor/CursorAutoUpdateRow";

function makeStatus(overrides: Partial<Record<string, unknown>> = {}) {
  return {
    platform: "macos",
    cursor_version: "1.0.0",
    compatibility: "in_range",
    ca: "ready",
    configured_models: 1,
    enabled_models: 1,
    integration: "disabled",
    settings_applied: false,
    auto_update_enabled: true,
    proxy_url: null,
    ca_install_command: null,
    cursor_running: false,
    public_tab_outage_count: 0,
    ...overrides,
  };
}

function renderRow() {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  return render(
    <QueryClientProvider client={client}>
      <ApiScopeProvider instanceId="test-auto-update">
        <CursorAutoUpdateRow />
      </ApiScopeProvider>
    </QueryClientProvider>,
  );
}

describe("CursorAutoUpdateRow", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("reads live auto-update state, toggles it, and prompts to restart when Cursor is running", async () => {
    let autoUpdateEnabled = true;
    let restartCalled = false;

    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url.includes("/api/v2/harness/cursor/status")) {
        return new Response(JSON.stringify(makeStatus({ auto_update_enabled: autoUpdateEnabled })), {
          status: 200,
          headers: { "content-type": "application/json" },
        });
      }
      if (url.includes("/api/v2/harness/cursor/auto-update") && init?.method === "PUT") {
        const body = JSON.parse(String(init.body ?? "{}")) as { enabled?: boolean };
        autoUpdateEnabled = Boolean(body.enabled);
        return new Response(
          JSON.stringify(makeStatus({ auto_update_enabled: autoUpdateEnabled, cursor_running: true })),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      if (url.includes("/api/v2/harness/cursor/restart") && init?.method === "POST") {
        restartCalled = true;
        return new Response(
          JSON.stringify(makeStatus({ auto_update_enabled: autoUpdateEnabled, cursor_running: true })),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      return new Response("{}", { status: 404 });
    });
    vi.stubGlobal("fetch", fetchMock);

    renderRow();

    const toggle = await screen.findByRole("switch", { name: "Cursor 自动更新" });
    await waitFor(() => expect(toggle).not.toBeDisabled());
    expect(toggle).toHaveAttribute("aria-checked", "true");
    expect(screen.getByText("允许更新")).toBeInTheDocument();
    expect(screen.getByText(/当前允许自动更新/)).toBeInTheDocument();

    fireEvent.click(toggle);

    expect(await screen.findByText("Cursor 自动更新已关闭，是否重启 Cursor？")).toBeInTheDocument();
    expect(toggle).toHaveAttribute("aria-checked", "false");
    expect(screen.getByText("禁止更新")).toBeInTheDocument();
    expect(screen.getByText(/当前禁止自动更新/)).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "立即重启" }));

    await waitFor(() => expect(restartCalled).toBe(true));
    await waitFor(() => {
      expect(screen.queryByText("Cursor 自动更新已关闭，是否重启 Cursor？")).not.toBeInTheDocument();
    });
  });

  it("does not prompt to restart when Cursor is not running", async () => {
    let autoUpdateEnabled = false;

    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url.includes("/api/v2/harness/cursor/status")) {
        return new Response(JSON.stringify(makeStatus({ auto_update_enabled: autoUpdateEnabled })), {
          status: 200,
          headers: { "content-type": "application/json" },
        });
      }
      if (url.includes("/api/v2/harness/cursor/auto-update") && init?.method === "PUT") {
        const body = JSON.parse(String(init.body ?? "{}")) as { enabled?: boolean };
        autoUpdateEnabled = Boolean(body.enabled);
        return new Response(
          JSON.stringify(makeStatus({ auto_update_enabled: autoUpdateEnabled, cursor_running: false })),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      return new Response("{}", { status: 404 });
    });
    vi.stubGlobal("fetch", fetchMock);

    renderRow();

    const toggle = await screen.findByRole("switch", { name: "Cursor 自动更新" });
    await waitFor(() => expect(toggle).not.toBeDisabled());
    expect(toggle).toHaveAttribute("aria-checked", "false");

    fireEvent.click(toggle);

    await waitFor(() => expect(toggle).toHaveAttribute("aria-checked", "true"));
    expect(screen.queryByText("Cursor 自动更新已开启，是否重启 Cursor？")).not.toBeInTheDocument();
  });
});
