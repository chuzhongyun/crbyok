import { describe, expect, it } from "vitest";
import { localChat, providerPresets, requestPreview } from "../../src/features/providers/presets";
import { emptyProviderDraft } from "../../src/features/providers/ProviderConnectionPanel";

describe("provider presets", () => {
  it("previews the endpoint without leaking URL credentials", () => {
    const form = emptyProviderDraft().form;
    const previews = providerPresets.map((preset) => requestPreview({ ...form, ...preset }));
    expect(previews).toEqual([
      "https://api.openai.com/v1/responses",
      "https://api.anthropic.com/v1/messages",
      "https://generativelanguage.googleapis.com/v1beta/models/{model}:streamGenerateContent",
      "https://api.deepseek.com/v1/chat/completions",
      "https://openrouter.ai/api/v1/chat/completions",
      "http://127.0.0.1:11434/v1/chat/completions",
    ]);
    expect(requestPreview({ ...form, base_url: "https://a:b@example.com/v1/?key=private" })).toBe("https://example.com/v1/responses");
    expect(localChat({ ...form, ...providerPresets[5] })).toBe(true);
    expect(localChat({ ...form, ...providerPresets[5], base_url: "http://remote.test:11434" })).toBe(false);
  });
});
