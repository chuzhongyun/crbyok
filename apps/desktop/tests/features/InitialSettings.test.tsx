import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { verifyTestInstance } from "./verifiedScope";
import { InitialSettings } from "../../src/features/onboarding/InitialSettings";
import { TooltipProvider } from "../../src/ui/Tooltip";

const VerifiedScope = verifyTestInstance("test-instance");

function wrap(ui: React.ReactNode) {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  return (
    <QueryClientProvider client={client}>
      <VerifiedScope>
        <TooltipProvider>{ui}</TooltipProvider>
      </VerifiedScope>
    </QueryClientProvider>
  );
}

describe("InitialSettings", () => {
  afterEach(() => {
    sessionStorage.clear();
  });

  it.each([["Cursor", "cursor"], ["Codex", "codex"], ["Claude Code", "claude_code"]])("confirms quota and applies only %s settings", async (label, client) => {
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

    const onConfirmed = vi.fn();
    render(wrap(<InitialSettings onClose={vi.fn()} onConfirmed={onConfirmed} />));

    expect(await screen.findByText("高级设置")).toBeInTheDocument();
    expect(screen.getByText(/~\/\.cursor-byok-v3/)).toBeInTheDocument();

    expect(await screen.findByText("官方直连（推荐）")).toHaveAttribute("aria-pressed", "true");
    fireEvent.click(screen.getByRole("button", { name: label }));
    if (client === "cursor") {
      fireEvent.click(screen.getByRole("button", { name: "使用公益服务" }));
      const hint = screen.getByText("TAB 补全服务").nextElementSibling!;
      fireEvent.pointerMove(hint, { pointerType: "mouse", buttons: 0 });
      expect(await screen.findByRole("tooltip")).toHaveTextContent("https://crbyok-tab.cznova.com/");
      fireEvent.pointerLeave(hint);
      fireEvent.click(screen.getByRole("button", { name: "自定义" }));
      expect(screen.getByPlaceholderText("https://crbyok-tab.cznova.com/")).toHaveValue("");
      fireEvent.click(screen.getByText("官方直连（推荐）"));
    } else {
      expect(screen.queryByText("官方直连（推荐）")).toBeNull();
    }
    const input = screen.getByLabelText("确认磁盘配额（GiB）");
    fireEvent.change(input, { target: { value: "8" } });
    fireEvent.click(screen.getByRole("button", { name: "保存配置" }));

    await waitFor(() => {
      const tabPutCall = fetchMock.mock.calls.find(
        ([url, init]) => String(url).includes("/api/v2/settings/tab") && init?.method === "PUT",
      );
      expect(onConfirmed).toHaveBeenCalledWith(client);
      if (client === "cursor") {
        expect(JSON.parse(String(tabPutCall?.[1]?.body))).toEqual({ mode: "direct", address: "" });
      } else {
        expect(tabPutCall).toBeUndefined();
      }

      const putCall = fetchMock.mock.calls.find(
        ([url, init]) => String(url).includes("/api/v2/storage/quota") && init?.method === "PUT",
      );
      expect(putCall).toBeDefined();
      const body = JSON.parse(String(putCall?.[1]?.body));
      expect(body.limit_bytes).toBe(8 * 1024 ** 3);
    });
  });
});
