import type { JsonValue, PluginContext } from "../plugin.ts";
import type { LlmContentPart, LlmRequest, ModelEvent, ProviderOutput } from "../provider.ts";

export const REPLAY_KIND = "anthropic_messages";

export class HttpError extends Error {
  constructor(readonly status: number, readonly body: string) {
    super(`HTTP ${status}: ${body}`);
  }
}

export type AnthropicMessagesCall = {
  url: string;
  model: string;
  request: LlmRequest;
  headers?: Record<string, string>;
  extraBody?: Record<string, JsonValue>;
};

function record(value: unknown): Record<string, unknown> | null {
  return value !== null && typeof value === "object" && !Array.isArray(value)
    ? value as Record<string, unknown>
    : null;
}

function text(value: unknown): string | null {
  return typeof value === "string" ? value : null;
}

function count(value: unknown): number | null {
  return typeof value === "number" && Number.isFinite(value) ? value : null;
}

function contentBlocks(parts: LlmContentPart[]): JsonValue[] {
  const blocks: JsonValue[] = [];
  for (const part of parts) {
    if (part.type === "text") {
      if (part.text) blocks.push({ type: "text", text: part.text });
    } else {
      blocks.push({
        type: "image",
        source: {
          type: "base64",
          media_type: part.mediaType,
          data: part.dataBase64,
        },
      });
    }
  }
  return blocks;
}

export function buildAnthropicBody(call: AnthropicMessagesCall): Record<string, JsonValue> {
  const messages: Array<{ role: "user" | "assistant"; content: JsonValue[] }> = [];
  const pushRole = (role: "user" | "assistant", blocks: JsonValue[]) => {
    if (blocks.length === 0) return;
    const prev = messages[messages.length - 1];
    if (prev && prev.role === role) {
      prev.content.push(...blocks);
    } else {
      messages.push({ role, content: [...blocks] });
    }
  };

  for (const message of call.request.messages) {
    if (message.role === "assistant") {
      const blocks: JsonValue[] = [];
      if (message.thinking) {
        const signature = message.replayState?.providerKind === REPLAY_KIND
          ? text(record(message.replayState.value)?.signature)
          : null;
        if (signature) {
          blocks.push({ type: "thinking", thinking: message.thinking, signature });
        }
      }
      if (message.text) {
        blocks.push({ type: "text", text: message.text });
      }
      for (const toolCall of message.toolCalls) {
        blocks.push({
          type: "tool_use",
          id: toolCall.callId,
          name: toolCall.name,
          input: record(toolCall.arguments) ? toolCall.arguments : {},
        });
      }
      pushRole("assistant", blocks);
    } else if (message.role === "tool") {
      const toolContent: JsonValue = message.parts.length > 0
        ? contentBlocks(message.parts)
        : message.content;
      pushRole("user", [{
        type: "tool_result",
        tool_use_id: message.callId,
        content: toolContent,
        ...(message.isError ? { is_error: true } : {}),
      }]);
    } else if (message.role === "user") {
      pushRole("user", contentBlocks(message.content));
    }
  }

  const body: Record<string, JsonValue> = {
    model: call.model,
    max_tokens: call.request.maxOutputTokens ?? 8192,
    stream: true,
    messages,
  };
  if (call.request.instructions) {
    body.system = call.request.instructions;
  }
  if (call.request.tools.length > 0) {
    body.tools = call.request.tools.map((tool) => ({
      name: tool.name,
      description: tool.description,
      input_schema: tool.parameters,
    }));
  }
  return { ...body, ...call.extraBody };
}

function mapStopReason(reason: string | null, hasTools: boolean): "stop" | "length" | "tool-use" {
  if (reason === "tool_use") return "tool-use";
  if (reason === "max_tokens") return "length";
  if (reason === "end_turn" || reason === "stop_sequence") return "stop";
  return hasTools ? "tool-use" : "stop";
}

async function readBody(lines: AsyncIterable<string>): Promise<string> {
  const collected: string[] = [];
  for await (const line of lines) collected.push(line);
  return collected.join("\n");
}

type BlockState =
  | { kind: "text" }
  | { kind: "thinking" }
  | { kind: "tool_use"; toolIndex: number };

export async function streamAnthropicMessages(
  call: AnthropicMessagesCall,
  output: ProviderOutput,
  context: PluginContext,
): Promise<void> {
  const response = await context.network.stream(call.url, {
    method: "POST",
    headers: {
      accept: "text/event-stream",
      "content-type": "application/json",
      "anthropic-version": "2023-06-01",
      ...call.headers,
    },
    body: JSON.stringify(buildAnthropicBody(call)),
  });
  if (response.status < 200 || response.status >= 300) {
    throw new HttpError(response.status, await readBody(response.lines));
  }

  const blocks = new Map<number, BlockState>();
  let nextToolIndex = 0;
  let signature = "";
  let stopReason: string | null = null;
  let inputTokens: number | null = null;
  let outputTokens: number | null = null;
  let cacheReadTokens: number | null = null;
  let cacheWriteTokens: number | null = null;

  for await (const line of response.lines) {
    if (!line.startsWith("data:")) continue;
    const payload = line.slice(5).trim();
    if (!payload || payload === "[DONE]") continue;
    let value: Record<string, unknown>;
    try {
      value = record(JSON.parse(payload)) ?? {};
    } catch {
      continue;
    }
    const eventType = text(value.type);
    if (eventType === "error") {
      const err = record(value.error);
      throw new Error(text(err?.message) ?? JSON.stringify(value.error ?? value));
    }
    if (eventType === "message_start") {
      const usage = record(record(value.message)?.usage);
      if (usage) {
        inputTokens = count(usage.input_tokens) ?? inputTokens;
        outputTokens = count(usage.output_tokens) ?? outputTokens;
        cacheReadTokens = count(usage.cache_read_input_tokens) ?? cacheReadTokens;
        cacheWriteTokens = count(usage.cache_creation_input_tokens) ?? cacheWriteTokens;
      }
      continue;
    }
    if (eventType === "content_block_start") {
      const index = count(value.index);
      const block = record(value.content_block);
      if (index === null || !block) continue;
      const blockType = text(block.type);
      if (blockType === "text") {
        blocks.set(index, { kind: "text" });
        output.emit({ type: "text-start" });
        const initial = text(block.text);
        if (initial) output.emit({ type: "text-delta", text: initial });
      } else if (blockType === "thinking") {
        blocks.set(index, { kind: "thinking" });
        output.emit({ type: "thinking-start" });
        const initial = text(block.thinking);
        if (initial) output.emit({ type: "thinking-delta", text: initial });
      } else if (blockType === "tool_use") {
        const toolIndex = nextToolIndex++;
        blocks.set(index, { kind: "tool_use", toolIndex });
        output.emit({
          type: "tool-call-start",
          index: toolIndex,
          callId: text(block.id) ?? `call-${toolIndex}`,
          name: text(block.name) ?? "tool",
        });
      }
      continue;
    }
    if (eventType === "content_block_delta") {
      const index = count(value.index);
      const delta = record(value.delta);
      if (index === null || !delta) continue;
      const state = blocks.get(index);
      const deltaType = text(delta.type);
      if (deltaType === "text_delta" && state?.kind === "text") {
        const chunk = text(delta.text);
        if (chunk) output.emit({ type: "text-delta", text: chunk });
      } else if (deltaType === "thinking_delta" && state?.kind === "thinking") {
        const chunk = text(delta.thinking);
        if (chunk) output.emit({ type: "thinking-delta", text: chunk });
      } else if (deltaType === "signature_delta" && state?.kind === "thinking") {
        const chunk = text(delta.signature);
        if (chunk) signature += chunk;
      } else if (deltaType === "input_json_delta" && state?.kind === "tool_use") {
        const chunk = text(delta.partial_json);
        if (chunk) {
          output.emit({
            type: "tool-call-arguments-delta",
            index: state.toolIndex,
            delta: chunk,
          });
        }
      }
      continue;
    }
    if (eventType === "content_block_stop") {
      const index = count(value.index);
      if (index === null) continue;
      const state = blocks.get(index);
      if (!state) continue;
      blocks.delete(index);
      if (state.kind === "text") output.emit({ type: "text-end" });
      else if (state.kind === "thinking") output.emit({ type: "thinking-end" });
      else if (state.kind === "tool_use") output.emit({ type: "tool-call-end", index: state.toolIndex });
      continue;
    }
    if (eventType === "message_delta") {
      const delta = record(value.delta);
      const reason = text(delta?.stop_reason);
      if (reason) stopReason = reason;
      const usage = record(value.usage);
      if (usage) {
        outputTokens = count(usage.output_tokens) ?? outputTokens;
        inputTokens = count(usage.input_tokens) ?? inputTokens;
        cacheReadTokens = count(usage.cache_read_input_tokens) ?? cacheReadTokens;
        cacheWriteTokens = count(usage.cache_creation_input_tokens) ?? cacheWriteTokens;
      }
      continue;
    }
  }

  // Close any unclosed blocks cleanly.
  for (const state of blocks.values()) {
    if (state.kind === "text") output.emit({ type: "text-end" });
    else if (state.kind === "thinking") output.emit({ type: "thinking-end" });
    else if (state.kind === "tool_use") output.emit({ type: "tool-call-end", index: state.toolIndex });
  }
  if (inputTokens !== null || outputTokens !== null) {
    const total = inputTokens !== null && outputTokens !== null ? inputTokens + outputTokens : null;
    const usageEvent: ModelEvent = {
      type: "usage",
      usage: {
        inputTokens,
        outputTokens,
        totalTokens: total,
        cacheReadTokens,
        cacheWriteTokens,
        reasoningTokens: null,
      },
    };
    output.emit(usageEvent);
  }
  if (signature) {
    output.emit({
      type: "replay-state",
      providerKind: REPLAY_KIND,
      value: { signature },
    });
  }
  output.emit({ type: "done", reason: mapStopReason(stopReason, nextToolIndex > 0) });
}
