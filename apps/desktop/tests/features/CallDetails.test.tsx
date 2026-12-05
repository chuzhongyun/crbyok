import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { CallSummary, Model, PluginDescriptor } from "../../src/api/generated";
import { CallDetails } from "../../src/features/calls/CallDetails";
import { resolveCallSource } from "../../src/features/calls/callSource";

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
