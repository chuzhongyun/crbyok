import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { CallSummary, Model, PluginDescriptor } from "../../src/api/generated";
import { CallDetails } from "../../src/features/calls/CallDetails";
import { callKindLabel, resolveCallClient, resolveCallSource } from "../../src/features/calls/callSource";

function makeCall(overrides: Partial<CallSummary> = {}): CallSummary {
  return {
    call_kind: "provider_llm",
    route: "local_byok",
    call_id: "call-1",
    run_id: "run-1",
    conversation_id: "conv-1",
    provider_call_index: 1,
    model_hash: "model-1",
    provider_type: "anthropic",
    provider_url: "https://api.anthropic.com/v1/messages",
    request_type: "messages",
    request_url: "https://api.anthropic.com/v1/messages",
    model_id: "claude-sonnet-4",
    display_name: "Claude Sonnet 4",
    reasoning_effort: "high",
    fast: false,
    status: "completed",
    finish_reason: "stop",
    created_at_ms: 1700000000000,
    request_started_at_ms: null,
    response_headers_at_ms: null,
    first_event_at_ms: null,
    first_text_at_ms: null,
    first_valid_response_at_ms: null,
    finished_at_ms: null,
    queue_ms: 2,
    ttfb_ms: 120,
    ttfr_ms: 150,
    ttft_ms: 180,
    duration_ms: 800,
    input_tokens: 100,
    output_tokens: 50,
    total_tokens: 150,
    cache_read_tokens: 0,
    cache_write_tokens: 0,
    reasoning_tokens: null,
    message_count: 2,
    tool_count: 0,
    request_bytes: 1024,
    response_bytes: 512,
    stream_event_count: 4,
    http_status: 200,
    error_kind: null,
    error_message: null,
    detailed: false,
    ...overrides,
  };
}

const sampleModels = [
  {
    id: "model-1",
    group_name: "DeepSeek",
    base_url: "https://api.deepseek.com",
  },
] as Model[];

const samplePlugins = [
  {
    id: "magpie-raccoon",
    name: "商汤小浣熊",
  },
  {
    id: "amazon-quick",
    name: "Amazon Quick",
  },
] as PluginDescriptor[];

describe("resolveCallSource", () => {
  it("resolves installed plugin names and falls back to plugin id when uninstalled", () => {
    const installed = makeCall({
      route: "plugin",
      provider_type: "plugin",
      model_hash: "plugin:magpie-raccoon/raccoon/deepseek-v3",
      provider_url: "plugin://magpie-raccoon/raccoon",
    });
    expect(resolveCallSource(installed, sampleModels, samplePlugins)).toBe("商汤小浣熊");

    const uninstalled = makeCall({
      route: "plugin",
      provider_type: "plugin",
      model_hash: "plugin:magpie-dumate-plus/dumate/glm-5",
      provider_url: "plugin://magpie-dumate-plus/dumate",
    });
    expect(resolveCallSource(uninstalled, sampleModels, samplePlugins)).toBe("magpie-dumate-plus");
  });

  it("resolves standard BYOK provider group names, host fallbacks, and Cursor official calls", () => {
    expect(resolveCallSource(makeCall(), sampleModels, samplePlugins)).toBe("DeepSeek");

    const deletedModelCall = makeCall({
      model_hash: "deleted-model",
      provider_url: "https://relay.example.com/v1/messages",
    });
    expect(resolveCallSource(deletedModelCall, sampleModels, samplePlugins)).toBe("relay.example.com");

    const official = makeCall({
      call_kind: "cursor_official",
      route: "cursor_official",
    });
    expect(resolveCallSource(official, sampleModels, samplePlugins)).toBe("Cursor 官方");
  });
});

describe("CallDetails", () => {
  it.each(["acp:cursor:codex:1", "acp:cursor:antigravity:2", "acp:panel:codex:3", "acp:delegate:antigravity:4"])(
    "shows only recorded fields for %s even when byte counters survive cleanup",
    (call_id) => {
      const call = makeCall({
        call_id, detailed: true, route: "plugin", provider_type: "plugin",
        agent_details: { request: false, response: false, cursor_trace: false },
        http_status: null, ttfb_ms: null, ttfr_ms: null, ttft_ms: null,
        reasoning_effort: null, total_tokens: null, output_tokens: 0, finish_reason: " ",
      });
      render(<CallDetails call={call} request={null} chunks={[]} trace={null} onTabChange={() => {}} />);
      expect(screen.queryByRole("tablist")).toBeNull();
      expect(screen.getByText("成功")).toBeVisible();
      fireEvent.click(screen.getByText("技术详情"));
      for (const label of [
        "思考强度", "Total Token", "Finish Reason", "Fast", "TTFB", "HTTP Status", "Cursor HTTP 版本",
        "最终请求地址", "工具数", "上游调用序号", "详细记录", "Error Kind", "未记录", "-",
      ]) expect(screen.queryByText(label)).toBeNull();
      expect(screen.getByText("Output Token").nextElementSibling).toHaveTextContent("0");
      expect(screen.getByText(call_id)).toBeVisible();
    },
  );

  it("offers only available agent payloads before lazy loading and keeps failures visible", () => {
    const call = makeCall({ call_id: "acp:cursor:codex:1", status: "failed", error_message: "Agent failed" });
    const details = (agent_details: CallSummary["agent_details"]) => (
      <CallDetails call={{ ...call, agent_details }} request={null} chunks={[]} trace={null} onTabChange={() => {}} />
    );
    const { rerender } = render(details({ request: true, response: false, cursor_trace: false }));
    const tabs = () => screen.getAllByRole("tab").map((el) => el.textContent);
    expect(tabs()).toEqual(["调用信息", "请求"]);
    fireEvent.click(screen.getByText("技术详情"));
    expect(screen.getByText("Agent failed")).toBeVisible();
    rerender(details({ request: false, response: true, cursor_trace: true }));
    expect(tabs()).toEqual(["调用信息", "响应流", "Cursor 追踪"]);
    rerender(<CallDetails call={makeCall()} request={null} chunks={[]} trace={null} onTabChange={() => {}} />);
    expect(tabs()).toEqual(["调用信息", "请求", "响应流", "Cursor 追踪"]);
  });

  it("labels Codex App Server separately for standalone chat, Cursor and subagents", () => {
    const call = makeCall({ call_id: "acp:panel:codex:1", route: "plugin", provider_type: "plugin" });
    expect(resolveCallClient(call).label).toBe("CR BYOK · Codex");
    expect(callKindLabel(call)).toBe("App Server");
    expect(callKindLabel({ ...call, call_id: "acp:delegate:codex:2" })).toBe("App Server · Task");
    expect(resolveCallClient({ ...call, call_id: "acp:cursor:codex:3" }).kind).toBe("cursor");
  });

  it("shows ACP effort and distinguishes panel prompts from Cursor turns and Task calls", () => {
    const call = makeCall({
      call_id: "acp:panel:1", route: "plugin", provider_type: "plugin",
      model_hash: "acp:antigravity:neon", display_name: "Antigravity · Neon",
      provider_url: "plugin://dev.crbyok.antigravity-acp/panel", reasoning_effort: "xhigh",
    });
    const delegate = { ...call, call_id: "acp:delegate:2" };
    expect(resolveCallClient(delegate).kind).toBe("cursor");
    expect(callKindLabel(delegate)).toBe("ACP · Task");
    expect(resolveCallClient({ ...call, call_id: "acp:cursor:3" }).kind).toBe("cursor");
    render(<CallDetails call={call} request={null} chunks={[]} trace={null} />);
    expect(screen.getByText("CR BYOK · ACP")).toBeVisible();
    expect(screen.getByText("ACP")).toBeVisible();
    expect(screen.getByText("xhigh")).toBeVisible();
    expect(screen.getByText("Antigravity · Neon").closest("a")).toBeNull();
  });

  it("separates actual calls from skipped candidates and hides irrelevant account ordinals", () => {
    const call = makeCall({
      routing: {
        group_id: "g",
        group_name: "日常",
        slug: "daily",
        request_id: "req",
        revision: "1",
        entry: "cursor",
        test: false,
        started_at_ms: 1,
        duration_ms: 2543,
        status: "completed",
        steps: [
          { model_id: "a", label: "自用 / deepseek-flash", reason: "manual", duration_ms: 0 },
          {
            model_id: "b",
            label: "商汤小浣熊 / raccoon / DeepSeek-V4.1-Flash-1214",
            reason: "completed",
            duration_ms: 2543,
            call_id: "call-1",
            account_attempt: 1,
          },
        ],
      },
    });
    render(<CallDetails call={call} request={null} chunks={[]} trace={null} />);
    expect(screen.getByText("DeepSeek-V4.1-Flash-1214")).toBeVisible();
    expect(screen.getByText("商汤小浣熊 · raccoon")).toBeVisible();
    expect(screen.getByText("2.54 s")).toBeVisible();
    expect(screen.queryByText("0 ms")).toBeNull();
    expect(screen.queryByText(/账号尝试/)).toBeNull();
    expect(screen.getByText("未选为固定模型")).not.toBeVisible();
    fireEvent.click(screen.getByText("已跳过 1 项"));
    expect(screen.getByText("未选为固定模型")).toBeVisible();
  });
  it("shows the recorded group and this attempt's model first even after a retry succeeds", () => {
    const call = makeCall({
      status: "failed",
      routing: {
        group_id: "group-1",
        group_name: "日常编程",
        slug: "coding",
        request_id: "req-1",
        revision: "1",
        entry: "cursor",
        test: false,
        started_at_ms: 1,
        duration_ms: 100,
        status: "completed",
        steps: [
          {
            call_id: "call-1",
            model_id: "model-1",
            label: "Claude Sonnet 4",
            reason: "error",
            duration_ms: 20,
          },
          { call_id: "call-2", model_id: "model-2", label: "GPT", reason: "completed", duration_ms: 80 },
        ],
      },
    });
    const { rerender } = render(<CallDetails call={call} request={null} chunks={[]} trace={null} />);
    expect(
      screen
        .getAllByRole("term")
        .slice(0, 2)
        .map((el) => el.textContent),
    ).toEqual(["路由组", "实际模型"]);
    expect(
      screen
        .getAllByRole("definition")
        .slice(0, 2)
        .map((el) => el.textContent),
    ).toEqual(["日常编程", "Claude Sonnet 4"]);

    expect(screen.getByText("group/coding")).not.toBeVisible();
    fireEvent.click(screen.getByText("技术详情"));
    expect(screen.getByText("group/coding")).toBeVisible();
    expect(screen.getByText("claude-sonnet-4")).toBeVisible();
    rerender(<CallDetails call={makeCall()} request={null} chunks={[]} trace={null} />);
    expect(screen.queryByText("路由组")).not.toBeInTheDocument();
    expect(screen.getByText("Claude Sonnet 4")).toBeVisible();
  });

  it("shows the recorded Cursor protocol without loading a trace and never guesses old values", () => {
    const details = (call: CallSummary) => (
      <CallDetails call={call} sourceLabel="自用" request={null} chunks={[]} trace={null} />
    );
    const { rerender } = render(details(makeCall({ cursor_http_version: "HTTP/2" })));
    expect(screen.getByText("Cursor HTTP 版本")).toBeInTheDocument();
    expect(screen.getByText("HTTP/2")).toBeInTheDocument();
    rerender(details(makeCall({ cursor_http_version: "HTTP/1.1" })));
    expect(screen.getByText("HTTP/1.1")).toBeInTheDocument();
    rerender(details(makeCall({ cursor_http_version: null })));
    expect(screen.getByText("未记录")).toBeInTheDocument();
    rerender(details(makeCall({ call_id: "harness:codex:1" })));
    expect(screen.queryByText("Cursor HTTP 版本")).not.toBeInTheDocument();
  });

  it("displays the resolved source label in the call info grid", () => {
    render(
      <CallDetails
        call={makeCall({
          route: "plugin",
          provider_type: "plugin",
          model_hash: "plugin:magpie-raccoon/raccoon/deepseek-v3",
          provider_url: "plugin://magpie-raccoon/raccoon",
        })}
        sourceLabel="商汤小浣熊"
        request={null}
        chunks={[]}
        trace={null}
      />,
    );

    expect(screen.getByText("来源")).toBeInTheDocument();
    expect(screen.getByText("商汤小浣熊")).toBeInTheDocument();
  });
});
