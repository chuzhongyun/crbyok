import { render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { CallSummary } from "../../src/api/generated";
import { preferences } from "../../src/app/preferences";
import { CallTable } from "../../src/features/calls/CallTable";
import { TooltipProvider } from "../../src/ui/Tooltip";

const sampleCall: CallSummary = {
  call_id: "call-1",
  call_kind: "llm",
  route: "byok",
  run_id: "run-1",
  conversation_id: "conv-1",
  provider_call_index: 0,
  model_hash: "hash-1",
  provider_type: "openai",
  provider_url: "https://example.com/v1",
  request_type: "cursor",
  request_url: "/chat",
  model_id: "gpt-4o",
  display_name: "Primary",
  status: "succeeded",
  finish_reason: "stop",
  created_at_ms: 1_700_000_000_000,
  request_started_at_ms: 1_700_000_000_000,
  response_headers_at_ms: 1_700_000_000_050,
  first_event_at_ms: 1_700_000_000_060,
  first_valid_response_at_ms: 1_700_000_000_070,
  first_text_at_ms: 1_700_000_000_080,
  finished_at_ms: 1_700_000_000_500,
  queue_ms: 5,
  ttfb_ms: 50,
  ttfr_ms: 70,
  ttft_ms: 80,
  duration_ms: 500,
  input_tokens: 100,
  output_tokens: 50,
  total_tokens: 150,
  cache_read_tokens: 20,
  cache_write_tokens: 10,
  reasoning_tokens: 0,
  message_count: 3,
  tool_count: 1,
  request_bytes: 512,
  response_bytes: 256,
  stream_event_count: 4,
  http_status: 200,
  error_kind: null,
  error_message: null,
  detailed: true,
  reasoning_effort: "medium",
  fast: false,
};

describe("CallTable", () => {
  it("renders 10 core columns in simple mode and full columns in expert mode", () => {
    preferences.setMode("simple");
    const { rerender } = render(
      <TooltipProvider>
        <CallTable calls={[sampleCall]} onDetails={vi.fn()} />
      </TooltipProvider>,
    );

    const simpleHeaders = screen.getAllByRole("columnheader").map((el) => el.textContent);
    expect(simpleHeaders).toHaveLength(10);
    expect(simpleHeaders).toContain("客户端");
    expect(simpleHeaders).not.toContain("TTFB");
    expect(simpleHeaders).not.toContain("Call ID");

    preferences.setMode("expert");
    rerender(
      <TooltipProvider>
        <CallTable calls={[sampleCall]} onDetails={vi.fn()} />
      </TooltipProvider>,
    );

    const expertHeaders = screen.getAllByRole("columnheader").map((el) => el.textContent);
    expect(expertHeaders.length).toBeGreaterThan(20);
    expect(expertHeaders).toContain("TTFB");
    expect(expertHeaders).toContain("Call ID");
  });

  it("distinguishes BYOK, plugin, and official Cursor routes", () => {
    preferences.setMode("simple");
    render(
      <TooltipProvider>
        <CallTable
          calls={[
            sampleCall,
            { ...sampleCall, call_id: "call-plugin", route: "plugin", provider_type: "plugin" },
            { ...sampleCall, call_id: "call-official", route: "cursor_official", provider_type: "cursor-official" },
          ]}
          onDetails={vi.fn()}
        />
      </TooltipProvider>,
    );
    expect(screen.getByText("BYOK")).toBeInTheDocument();
    expect(screen.getByText("插件")).toBeInTheDocument();
    expect(screen.getByText("Cursor 官方")).toBeInTheDocument();
  });

  it("renders inline source badges and client labels across harnesses", () => {
    preferences.setMode("simple");
    render(
      <TooltipProvider>
        <CallTable
          calls={[
            sampleCall,
            { ...sampleCall, call_id: "harness:codex:123" },
            { ...sampleCall, call_id: "harness:claude-code:456" },
            { ...sampleCall, call_id: "external-api:789" },
          ]}
          sourceForCall={() => "商汤小浣熊"}
          onDetails={vi.fn()}
        />
      </TooltipProvider>,
    );
    expect(screen.getAllByText("Primary").length).toBe(4);
    expect(screen.getAllByText("商汤小浣熊").length).toBe(4);
    expect(screen.getByText("Cursor")).toBeInTheDocument();
    expect(screen.getByText("Codex")).toBeInTheDocument();
    expect(screen.getByText("Claude Code")).toBeInTheDocument();
    expect(screen.getByText("外部 API")).toBeInTheDocument();
  });
});
