import { MemoryRouter } from "react-router-dom";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Provider } from "../../src/api/providers";
import { ClientBadges } from "../../src/features/providers/ClientTargetPicker";
import { ModelSettingsModal } from "../../src/features/models/ModelSettingsModal";
import { TooltipProvider } from "../../src/ui/Tooltip";

const sampleProvider: Provider = {
  id: "p1",
  sort_order: 1,
  name: "Multi Relay",
  icon: "",
  enabled: true,
  enabled_clients: ["cursor", "codex"],
  type: "openai",
  base_url: "https://relay.example.com",
  use_full_url: false,
  has_secret: true,
  openai_endpoint: "/v1/responses",
  openai_extra_params_enabled: false,
  openai_extra_params: {},
  custom_headers_enabled: false,
  custom_headers: {},
  anthropic_extra_params_enabled: false,
  anthropic_extra_params: {},
  discovered_models: ["gpt-5.4"],
  discovered_at_ms: null,
  created_at_ms: 0,
  updated_at_ms: 0,
  models: [
    {
      id: "m1",
      provider_id: "p1",
      sort_order: 1,
      model_id: "gpt-5.4",
      display_name: "GPT-5.4",
      tooltip_data: "",
      visible_clients: null,
      reasoning_effort: "high",
      supported_reasoning_levels: ["medium", "high"],
      context_window_tokens: 200_000,
      max_completion_tokens: 32_000,
      anthropic_max_tokens: null,
      anthropic_thinking_effort: null,
      thinking_budget_tokens: null,
      created_at_ms: 0,
      updated_at_ms: 0,
    },
  ],
};

afterEach(() => {
  cleanup();
});

describe("ModelSettingsModal multi-client configuration", () => {
  it("saves Gemini image usage separately from chat and offers testing only after saving", () => {
    const onSaveModel = vi.fn();
    render(
      <MemoryRouter><TooltipProvider>
        <ModelSettingsModal open provider={{ ...sampleProvider, type: "gemini" }} saving={false}
          onClose={vi.fn()} onSaveModel={onSaveModel} onTestModel={vi.fn()} />
      </TooltipProvider></MemoryRouter>,
    );
    fireEvent.click(screen.getByRole("button", { name: "图片生成模型" }));
    expect(screen.getByRole("switch", { name: "允许 Cursor 使用" })).toBeChecked();
    expect(screen.queryByRole("button", { name: /测试/ })).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "保存" }));
    expect(onSaveModel).toHaveBeenCalledWith("m1", expect.objectContaining({ image_generation: true }));
  });

  it("supports overriding visible_clients (respecting parent provider) and editing supported_reasoning_levels", async () => {
    const onSaveModel = vi.fn().mockResolvedValue(true);

    render(
      <MemoryRouter><TooltipProvider>
        <ModelSettingsModal
          open
          provider={sampleProvider}
          saving={false}
          onClose={vi.fn()}
          onSaveModel={onSaveModel}
          onTestModel={vi.fn()}
        />
      </TooltipProvider></MemoryRouter>,
    );

    expect(screen.getByRole("button", { name: "新建路由组" })).toBeEnabled();

    // Claude Code and Claude Desktop remain two independent toggle buttons.
    expect(screen.getByRole("button", { name: "Claude Code" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Claude Desktop" })).toBeDisabled();

    // Turn off inherit switch so we can restrict this model to Codex only.
    fireEvent.click(screen.getByRole("switch", { name: "跟随供应商客户端设置" }));
    fireEvent.click(screen.getByRole("button", { name: "Cursor" }));

    // Add "max" to supported_reasoning_levels.
    fireEvent.click(screen.getByRole("button", { name: "max" }));

    fireEvent.click(screen.getByRole("button", { name: "保存" }));

    await waitFor(() => {
      expect(onSaveModel).toHaveBeenCalledWith(
        "m1",
        expect.objectContaining({
          visible_clients: ["codex"],
          supported_reasoning_levels: ["medium", "high", "max"],
        }),
      );
    });
  });

  it("merges Claude Code and Claude Desktop into one icon chip with full/partial states and detailed tooltip", () => {
    const { rerender, container } = render(
      <TooltipProvider>
        <ClientBadges clients={["cursor", "codex", "claude_code", "claude_desktop"]} />
      </TooltipProvider>,
    );

    expect(container.querySelectorAll("[data-client-chip]").length).toBe(3);
    const fullClaude = container.querySelector('[data-client-chip="claude"]');
    expect(fullClaude).not.toBeNull();
    expect(fullClaude?.getAttribute("data-partial")).toBeNull();
    expect(screen.getByLabelText("已分发：Cursor · Codex · Claude Code / Claude Desktop")).toBeTruthy();

    rerender(
      <TooltipProvider>
        <ClientBadges clients={["cursor", "claude_code"]} />
      </TooltipProvider>,
    );
    expect(container.querySelectorAll("[data-client-chip]").length).toBe(2);
    const codeOnly = container.querySelector('[data-client-chip="claude"]');
    expect(codeOnly?.getAttribute("data-partial")).toBe("true");
    expect(screen.getByLabelText("已分发：Cursor · Claude Code")).toBeTruthy();

    rerender(
      <TooltipProvider>
        <ClientBadges clients={["claude_desktop"]} />
      </TooltipProvider>,
    );
    expect(container.querySelectorAll("[data-client-chip]").length).toBe(1);
    const desktopOnly = container.querySelector('[data-client-chip="claude"]');
    expect(desktopOnly?.getAttribute("data-partial")).toBe("true");
    expect(screen.getByLabelText("已分发：Claude Desktop")).toBeTruthy();
  });
});
