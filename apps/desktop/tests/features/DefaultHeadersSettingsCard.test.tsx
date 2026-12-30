import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { verifyTestInstance } from "./verifiedScope";
import { DefaultHeadersSettingsCard } from "../../src/features/settings/DefaultHeadersSettingsCard";

const VerifiedScope = verifyTestInstance("test-default-headers");

vi.mock("../../src/ui/JsonEditor", () => ({
  JsonEditor: ({ value, onChange, ariaLabel, className }: {
    value: string;
    onChange?: (next: string) => void;
    ariaLabel: string;
    className?: string;
  }) => (
    <textarea
      aria-label={ariaLabel}
      className={className}
      value={value}
      onChange={(event) => onChange?.(event.target.value)}
    />
  ),
}));

function renderCard() {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  return render(
    <QueryClientProvider client={client}>
      <VerifiedScope>
        <DefaultHeadersSettingsCard />
      </VerifiedScope>
    </QueryClientProvider>,
  );
}

describe("DefaultHeadersSettingsCard", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("loads dynamic presets, fills the editor, allows user edits, and saves", async () => {
    const savedBodies: Array<{
      enabled: boolean;
      headers: Record<string, string>;
      provider_scope?: string;
    }> = [];

    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url.includes("/api/v2/settings/default-headers/presets")) {
        return new Response(
          JSON.stringify({
            presets: [
              {
                id: "claude_code",
                headers: {
                  Accept: "application/json",
                  "User-Agent": "claude-cli/2.1.330 (external, sdk-cli)",
                  "X-Claude-Code-Session-Id": "{{session_id}}",
                  "X-Stainless-Arch": "x64",
                  "X-Stainless-OS": "MacOS",
                },
              },
              {
                id: "codex",
                headers: {
                  accept: "text/event-stream",
                  originator: "codex_exec",
                  "session-id": "{{session_id}}",
                  "x-client-request-id": "{{request_id}}",
                },
              },
            ],
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      if (url.includes("/api/v2/settings/default-headers") && init?.method === "PUT") {
        const parsed = JSON.parse(String(init.body ?? "{}")) as { enabled: boolean; headers: Record<string, string> };
        savedBodies.push(parsed);
        return new Response(JSON.stringify(parsed), {
          status: 200,
          headers: { "content-type": "application/json" },
        });
      }
      if (url.includes("/api/v2/settings/default-headers")) {
        return new Response(JSON.stringify({ enabled: false, headers: {} }), {
          status: 200,
          headers: { "content-type": "application/json" },
        });
      }
      return new Response("{}", { status: 404 });
    });
    vi.stubGlobal("fetch", fetchMock);

    renderCard();

    const toggle = await screen.findByRole("switch", { name: "覆盖默认请求头" });
    fireEvent.click(toggle);

    const claudePresetButton = await screen.findByRole("button", { name: "Claude Code (claude-cli)" });
    const codexPresetButton = screen.getByRole("button", { name: "Codex" });

    fireEvent.click(claudePresetButton);
    const editor = screen.getByLabelText("默认请求头") as HTMLTextAreaElement;
    expect(editor.value).toContain("claude-cli/2.1.330");
    expect(editor.value).toContain("{{session_id}}");

    fireEvent.click(codexPresetButton);
    expect(editor.value).toContain("codex_exec");
    expect(editor.value).toContain("{{request_id}}");

    // User can customize after applying a preset.
    const edited = JSON.parse(editor.value) as Record<string, string>;
    edited["x-custom-note"] = "edited";
    fireEvent.change(editor, { target: { value: JSON.stringify(edited, null, 2) } });

    fireEvent.click(screen.getByRole("button", { name: "保存" }));

    await waitFor(() => expect(savedBodies).toHaveLength(1));
    expect(savedBodies[0].enabled).toBe(true);
    expect(savedBodies[0].headers.originator).toBe("codex_exec");
    expect(savedBodies[0].headers["x-custom-note"]).toBe("edited");
    // Untouched scope applies to custom HTTP providers only.
    expect(savedBodies[0].provider_scope).toBe("custom_only");
  });

  it("selects and saves a provider scope", async () => {
    const savedBodies: Array<{ enabled: boolean; provider_scope?: string }> = [];
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url.includes("/api/v2/settings/default-headers/presets")) {
        return new Response(JSON.stringify({ presets: [] }), {
          status: 200,
          headers: { "content-type": "application/json" },
        });
      }
      if (url.includes("/api/v2/settings/default-headers") && init?.method === "PUT") {
        const parsed = JSON.parse(String(init.body ?? "{}")) as { enabled: boolean; provider_scope?: string };
        savedBodies.push(parsed);
        return new Response(JSON.stringify({ ...parsed, headers: {} }), {
          status: 200,
          headers: { "content-type": "application/json" },
        });
      }
      if (url.includes("/api/v2/settings/default-headers")) {
        return new Response(JSON.stringify({ enabled: true, headers: { "X-A": "1" }, provider_scope: "custom_only" }), {
          status: 200,
          headers: { "content-type": "application/json" },
        });
      }
      return new Response("{}", { status: 404 });
    });
    vi.stubGlobal("fetch", fetchMock);

    renderCard();

    expect(await screen.findByRole("button", { name: "仅自定义供应商" })).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByRole("button", { name: "仅插件供应商" })).toHaveAttribute("aria-pressed", "false");
    expect(screen.getByRole("button", { name: "全部供应商" })).toHaveAttribute("aria-pressed", "false");
    expect(screen.getByRole("button", { name: "全部不生效" })).toHaveAttribute("aria-pressed", "false");

    fireEvent.click(screen.getByRole("button", { name: "全部供应商" }));
    expect(screen.getByRole("button", { name: "全部供应商" })).toHaveAttribute("aria-pressed", "true");
    expect(savedBodies).toHaveLength(0); // saved together with the headers, not on click

    fireEvent.click(screen.getByRole("button", { name: "保存" }));
    await waitFor(() => expect(savedBodies).toHaveLength(1));
    expect(savedBodies[0]).toMatchObject({ enabled: true, provider_scope: "all" });

    fireEvent.click(screen.getByRole("button", { name: "全部不生效" }));
    fireEvent.click(screen.getByRole("button", { name: "取消" }));
    // Cancel returns to the last saved provider scope.
    expect(screen.getByRole("button", { name: "全部供应商" })).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByRole("button", { name: "全部不生效" })).toHaveAttribute("aria-pressed", "false");
  });

  it("only shows the plugin policy selector while the override is on", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const url = String(input);
        if (url.includes("/presets")) {
          return new Response(JSON.stringify({ presets: [] }), {
            status: 200,
            headers: { "content-type": "application/json" },
          });
        }
        return new Response(JSON.stringify({ enabled: false, headers: {}, provider_scope: "none" }), {
          status: 200,
          headers: { "content-type": "application/json" },
        });
      }),
    );

    renderCard();

    await screen.findByRole("switch", { name: "覆盖默认请求头" });
    expect(screen.queryByRole("group", { name: "插件生效策略" })).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("switch", { name: "覆盖默认请求头" }));
    expect(await screen.findByRole("group", { name: "供应商生效策略" })).toBeInTheDocument();
    // The saved scope is preserved while the override was off.
    expect(screen.getByRole("button", { name: "全部不生效" })).toHaveAttribute("aria-pressed", "true");
  });
});
