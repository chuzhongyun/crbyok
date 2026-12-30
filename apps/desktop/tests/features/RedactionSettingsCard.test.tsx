import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { verifyTestInstance } from "./verifiedScope";
import { DEFAULT_REDACTION_SETTINGS } from "../../src/api/settings";
import { RedactionSettingsCard } from "../../src/features/settings/RedactionSettingsCard";
import type { RedactionSettings } from "../../src/api/generated";

const VerifiedScope = verifyTestInstance("test-redaction");

function renderCard() {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  return render(
    <QueryClientProvider client={client}>
      <VerifiedScope>
        <RedactionSettingsCard />
      </VerifiedScope>
    </QueryClientProvider>,
  );
}

describe("RedactionSettingsCard", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("toggles redaction, enables shape mode, manages hidden custom words, previews, and saves", async () => {
    const savedBodies: RedactionSettings[] = [];

    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url.includes("/api/v2/settings/redaction/preview") && init?.method === "POST") {
        return new Response(
          JSON.stringify({
            masked_text: "key={{API_KEY_1234abcd}} word={{TERM_abcd1234}}",
            blocked: false,
            model_degraded: false,
            hits: [
              { kind: "API_KEY", finder: "rule", placeholder: "{{API_KEY_1234abcd}}", action: "mask", start: 4, end: 24 },
            ],
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      if (url.includes("/api/v2/settings/redaction/local-model")) {
        return new Response(
          JSON.stringify({
            model_id: "astrlink-guard",
            state: "not_downloaded",
            downloaded_bytes: 0,
            total_bytes: 38958270,
            loaded: false,
            error: null,
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      if (url.includes("/api/v2/settings/redaction") && init?.method === "PUT") {
        const parsed = JSON.parse(String(init.body ?? "{}")) as RedactionSettings;
        savedBodies.push(parsed);
        return new Response(JSON.stringify(parsed), {
          status: 200,
          headers: { "content-type": "application/json" },
        });
      }
      if (url.includes("/api/v2/settings/redaction")) {
        return new Response(JSON.stringify(DEFAULT_REDACTION_SETTINGS), {
          status: 200,
          headers: { "content-type": "application/json" },
        });
      }
      if (url.includes("/api/v2/models") || url.includes("/api/v2/providers")) {
        return new Response(JSON.stringify({ items: [] }), {
          status: 200,
          headers: { "content-type": "application/json" },
        });
      }
      if (url.includes("/api/v2/plugins")) {
        return new Response(JSON.stringify({ items: [] }), {
          status: 200,
          headers: { "content-type": "application/json" },
        });
      }
      return new Response("{}", { status: 404 });
    });
    vi.stubGlobal("fetch", fetchMock);

    renderCard();

    const masterSwitch = await screen.findByRole("switch", { name: "启用出站隐私脱敏" });
    fireEvent.click(masterSwitch);

    const shapeSwitch = await screen.findByRole("switch", { name: "保留密钥格式" });
    fireEvent.click(shapeSwitch);

    const auditLogSwitch = screen.getByRole("switch", { name: "记录脱敏审计日志" });
    fireEvent.click(auditLogSwitch);

    const wordInput = screen.getByPlaceholderText("例如：Nightjar, db.acme-corp.internal");
    fireEvent.change(wordInput, { target: { value: "Nightjar" } });
    fireEvent.keyDown(wordInput, { key: "Enter" });

    // Custom words are hidden as dots until Show is clicked.
    expect(screen.getByText("••••••")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "显示内容" }));
    expect(screen.getByText("Nightjar")).toBeTruthy();

    // Preview sandbox
    const previewInput = screen.getByPlaceholderText("粘贴示例文本（如 API Key、密码、邮箱或自定义词），查看上游实际收到的内容…");
    fireEvent.change(previewInput, { target: { value: "key=sk-proj-1234567890abcdef word=Nightjar" } });
    fireEvent.click(screen.getByRole("button", { name: "测试脱敏" }));
    expect(await screen.findByText("key={{API_KEY_1234abcd}} word={{TERM_abcd1234}}")).toBeTruthy();

    // Save
    fireEvent.click(screen.getByRole("button", { name: "保存" }));
    await waitFor(() => expect(savedBodies.length).toBe(1));
    expect(savedBodies[0]).toMatchObject({
      enabled: true,
      record_audit_log: false,
      shape_secrets: true,
      custom_words: ["Nightjar"],
    });
  });
});
