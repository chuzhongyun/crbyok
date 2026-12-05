import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiScopeProvider } from "../../src/app/ApiScope";
import { OnboardingModal } from "../../src/shell/OnboardingModal";
import { TooltipProvider } from "../../src/ui/Tooltip";

function wrap(ui: React.ReactNode) {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  return (
    <QueryClientProvider client={client}>
      <ApiScopeProvider instanceId="test-instance">
        <TooltipProvider>{ui}</TooltipProvider>
      </ApiScopeProvider>
    </QueryClientProvider>
  );
}

describe("OnboardingModal", () => {
  afterEach(() => {
    sessionStorage.clear();
  });

  it("prompts on unconfirmed standard-mode quota and submits the confirmed limit", async () => {
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url.includes("/api/v2/storage/quota") && (!init?.method || init.method === "GET")) {
        return new Response(
          JSON.stringify({
            enabled: true,
            configured_limit_bytes: null,
            effective_limit_bytes: 5 * 1024 ** 3,
            suggested_limit_bytes: 5 * 1024 ** 3,
            used_bytes: 1024,
            high_watermark_bytes: 4_500_000_000,
            low_watermark_bytes: 3_500_000_000,
            available_disk_bytes: 100 * 1024 ** 3,
            pressure: "normal",
            high_watermark_percent: 90,
            low_watermark_percent: 70,
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      if (url.includes("/api/v2/storage/quota") && init?.method === "PUT") {
        return new Response(
          JSON.stringify({
            enabled: true,
            configured_limit_bytes: 8 * 1024 ** 3,
            effective_limit_bytes: 8 * 1024 ** 3,
            suggested_limit_bytes: 5 * 1024 ** 3,
            used_bytes: 1024,
            high_watermark_bytes: 7_200_000_000,
            low_watermark_bytes: 5_600_000_000,
            available_disk_bytes: 100 * 1024 ** 3,
            pressure: "normal",
            high_watermark_percent: 90,
            low_watermark_percent: 70,
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      if (url.includes("/api/v2/settings/tab") && (!init?.method || init.method === "GET")) {
        return new Response(
          JSON.stringify({ mode: "direct", address: "" }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      if (url.includes("/api/v2/settings/tab") && init?.method === "PUT") {
        return new Response(
          String(init.body ?? JSON.stringify({ mode: "direct", address: "" })),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      if (url.includes("/api/v2/harness/cursor/status")) {
        return new Response(
          JSON.stringify({
            platform: "darwin",
            cursor_version: null,
            compatibility: "unknown",
            ca: "ready",
            configured_models: 0,
            enabled_models: 0,
            integration: "disabled",
            settings_applied: false,
            auto_update_enabled: true,
            proxy_url: null,
            ca_install_command: null,
            public_tab_outage_count: 0,
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      return new Response("{}", { status: 404 });
    });
    vi.stubGlobal("fetch", fetchMock);

    render(wrap(<OnboardingModal />));

    expect(await screen.findByText("欢迎使用 CR BYOK 2.0")).toBeInTheDocument();
    expect(screen.getByText(/~\/\.cursor-byok-v3/)).toBeInTheDocument();

    expect(screen.getByText("官方直连（推荐）")).toHaveAttribute("aria-pressed", "true");
    const input = screen.getByLabelText("确认磁盘配额（GiB）");
    fireEvent.change(input, { target: { value: "8" } });
    fireEvent.click(screen.getByRole("button", { name: "确认并开始使用" }));

    await waitFor(() => {
      const tabPutCall = fetchMock.mock.calls.find(
        ([url, init]) => String(url).includes("/api/v2/settings/tab") && init?.method === "PUT",
      );
      expect(tabPutCall).toBeDefined();
      expect(JSON.parse(String(tabPutCall?.[1]?.body))).toEqual({ mode: "direct", address: "" });

      const putCall = fetchMock.mock.calls.find(
        ([url, init]) => String(url).includes("/api/v2/storage/quota") && init?.method === "PUT",
      );
      expect(putCall).toBeDefined();
      const body = JSON.parse(String(putCall?.[1]?.body));
      expect(body.limit_bytes).toBe(8 * 1024 ** 3);
    });
  });
});
