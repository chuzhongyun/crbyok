import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { CallSummary } from "../../src/api/generated";
import { preferences } from "../../src/app/preferences";
import { CallTable } from "../../src/features/calls/CallTable";
import { TooltipProvider } from "../../src/ui/Tooltip";

vi.mock("../../src/ui/VirtualList", () => ({
  VirtualList: ({ items, children }: { items: CallSummary[]; children: (call: CallSummary) => React.ReactNode }) =>
    items.map((item) => <div key={item.call_id}>{children(item)}</div>),
}));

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
  status: "completed",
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
  it("omits synthetic transport fields and absent measurements from Agent expert rows", () => {
    preferences.setMode("expert");
    const call = { ...sampleCall, call_id: "acp:panel:codex:1", ttfb_ms: null, total_tokens: null };
    render(<CallTable calls={[call]} onDetails={vi.fn()} />);
    fireEvent.click(screen.getByText("技术详情"));
    expect(screen.getByText("App Server")).toBeVisible();
    expect(screen.getByText("Reasoning Token").nextElementSibling).toHaveTextContent("0");
    for (const label of ["HTTP", "Fast", "TTFB", "Total Token", "Call Index", "Error Message", "-"]) {
      expect(screen.queryByText(label)).toBeNull();
    }
    preferences.setMode("simple");
  });

  it("prefixes a routed plugin model with its group and keeps the plugin source", () => {
    const call: CallSummary = {
      ...sampleCall, route: "plugin", provider_type: "plugin",
      routing: {
        group_id: "g1", group_name: "日常编程", slug: "coding", request_id: "req-1", revision: "1",
        entry: "cursor", test: false, started_at_ms: 1, duration_ms: 100, status: "completed", steps: [],
      },
    };
    render(<CallTable calls={[call]} sourceForCall={() => "自用"} onDetails={vi.fn()} />);
    expect(screen.getByText("日常编程 → Primary")).toBeVisible();
    expect(screen.getByRole("button")).toHaveAttribute("title", "日常编程 → Primary · 自用 · 插件");
  });

  it("keeps the five core fields visible and expands technical details in expert mode", () => {
    preferences.setMode("simple");
    const { rerender } = render(
      <TooltipProvider>
        <CallTable calls={[sampleCall]} onDetails={vi.fn()} />
      </TooltipProvider>,
    );

    expect(screen.getByText("模型 / 来源")).toBeInTheDocument();
    expect(screen.getByText("耗时")).toBeInTheDocument();
    expect(screen.getByText("成功")).toBeVisible();
    expect(screen.queryByText("技术详情")).not.toBeInTheDocument();

    preferences.setMode("expert");
    rerender(
      <TooltipProvider>
        <CallTable calls={[sampleCall]} onDetails={vi.fn()} />
      </TooltipProvider>,
    );

    fireEvent.click(screen.getByText("技术详情"));
    expect(screen.getByText("Call ID")).toBeVisible();
    expect(screen.getByText("TTFB")).toBeVisible();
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
