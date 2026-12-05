import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiScopeProvider } from "../../src/app/ApiScope";
import { DefaultHeadersSettingsCard } from "../../src/features/settings/DefaultHeadersSettingsCard";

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
      <ApiScopeProvider instanceId="test-default-headers">
        <DefaultHeadersSettingsCard />
      </ApiScopeProvider>
    </QueryClientProvider>,
  );
}

describe("DefaultHeadersSettingsCard", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("loads dynamic presets, fills the editor, allows user edits, and saves", async () => {
    const savedBodies: Array<{ enabled: boolean; headers: Record<string, string> }> = [];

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
  });
});
