import { buildProviderSupport } from "./invoke.ts";
import { __descriptor, type PluginContext } from "../plugin.ts";

const context: PluginContext = {
  signal: new AbortController().signal,
  network: {
    async fetch() { throw new Error("Unexpected network request"); },
    async stream() { throw new Error("Unexpected streaming request"); },
  },
};

function fixture(providerType: "openai" | "anthropic", fetch: typeof globalThis.fetch) {
  return buildProviderSupport({
    providerId: "local", rawProviderId: "local", displayName: "Local", providerType,
    resourceType: "local-account", defaultNpm: "@ai-sdk/openai-compatible",
    defaultApi: "https://local.invalid/v1/chat/completions", cfgProvider: {}, cfgOptions: {},
    authHook: { loader: async () => ({ fetch }) }, authUpdateListeners: new Map(),
  });
}

const input = {
  model: { id: "test-image", displayName: "Image" }, resource: null,
  request: { prompt: "leaf", size: "1024x1024" },
};

Deno.test("OpenCode image adapter makes one non-streaming image request and returns the PNG", async () => {
  const png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
  let count = 0;
  const provider = fixture("openai", async (url, init) => {
    count++;
    const body = JSON.parse(String(init?.body));
    if (String(url) !== "https://local.invalid/v1/images/generations" || init?.method !== "POST"
      || init.redirect !== "error" || body.model !== input.model.id || body.n !== 1
      || body.prompt !== input.request.prompt || body.size !== input.request.size) {
      throw new Error("Incorrect image request");
    }
    return Response.json({ data: [{ b64_json: png }] });
  });
  if (!__descriptor({ providers: [provider] }).providers[0].supportsImageGeneration) {
    throw new Error("Missing image generation capability");
  }
  const result = await provider.generateImage!(input, context);
  if (result.status !== "completed" || result.b64_json !== png || count !== 1) {
    throw new Error("Expected exactly one image");
  }
});

Deno.test("unsupported providers and ambiguous or failed image responses never retry", async () => {
  const unsupported = fixture("anthropic", async () => Response.error());
  if (unsupported.generateImage) throw new Error("Unsupported image API");
  for (const response of [Response.json({ data: [{}, {}] }), new Response(null, { status: 429 })]) {
    let count = 0;
    const provider = fixture("openai", async () => { count++; return response; });
    const result = await provider.generateImage!(input, context);
    if (result.status === "completed" || count !== 1) throw new Error("Unexpected success or retry");
  }
});
