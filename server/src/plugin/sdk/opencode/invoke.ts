import type { ModelDefinition } from "../model.ts";
import type { NetworkEventStream, PluginContext } from "../plugin.ts";
import type { ProviderSupport, ProviderInvokeInput, ImageInvokeInput, ProviderOutput, ProviderResult, ImageResult } from "../provider.ts";
import { HttpError as AnthropicHttpError, streamAnthropicMessages } from "../protocol/anthropic_messages.ts";
import { HttpError as ChatHttpError, streamOpenAiChat } from "../protocol/openai_chat.ts";
import { HttpError as ResponsesHttpError, streamOpenAiResponses } from "../protocol/openai_responses.ts";
import { asJson, asRecord, type OpenCodeAuthHook, type OpenCodeHooks } from "./types.ts";

function normalizeModels(
  rawModels: unknown,
  defaultNpm: string,
  defaultApi: string,
): ModelDefinition[] {
  const result: ModelDefinition[] = [];
  const entries: Array<[string, Record<string, unknown>]> = [];
  if (Array.isArray(rawModels)) {
    for (const item of rawModels) {
      const obj = asRecord(item);
      if (obj && typeof obj.id === "string" && obj.id.trim()) {
        entries.push([obj.id.trim(), obj]);
      }
    }
  } else {
    const map = asRecord(rawModels);
    if (map) {
      for (const [key, value] of Object.entries(map)) {
        const obj = asRecord(value);
        if (!obj) continue;
        const id = typeof obj.id === "string" && obj.id.trim() ? obj.id.trim() : key;
        if (id) entries.push([id, obj]);
      }
    }
  }
  for (const [id, obj] of entries) {
    const limit = asRecord(obj.limit);
    const modalities = asRecord(obj.modalities);
    const api = asRecord(obj.api);
    const inputModalities = Array.isArray(modalities?.input) ? modalities.input : [];
    const maxOutputTokens =
      typeof limit?.output === "number" && Number.isFinite(limit.output) && limit.output > 0
        ? Math.round(limit.output)
        : undefined;
    result.push({
      id,
      displayName: typeof obj.name === "string" && obj.name.trim() ? obj.name.trim() : id,
      description: typeof obj.description === "string" ? obj.description : undefined,
      maxOutputTokens,
      capabilities: {
        images: inputModalities.includes("image"),
      },
      privateData: asJson({
        npm: typeof api?.npm === "string" ? api.npm : defaultNpm,
        url: typeof api?.url === "string" ? api.url : defaultApi,
      }),
    });
  }
  return result;
}

async function* responseLines(
  body: ReadableStream<Uint8Array> | null,
  onChunk?: (chunk: string) => Promise<void>,
): AsyncGenerator<string> {
  if (!body) return;
  const reader = body.pipeThrough(new TextDecoderStream()).getReader();
  let buffer = "";
  try {
    for (;;) {
      const { value, done } = await reader.read();
      if (done) break;
      if (value && onChunk) {
        await onChunk(value);
      }
      buffer += value;
      for (;;) {
        const idx = buffer.indexOf("\n");
        if (idx < 0) break;
        const line = buffer.slice(0, idx).replace(/\r$/, "");
        buffer = buffer.slice(idx + 1);
        yield line;
      }
    }
    if (buffer.length > 0) yield buffer.replace(/\r$/, "");
  } finally {
    reader.releaseLock();
  }
}

function makeDirectFetchContext(
  customFetch: (input: RequestInfo | URL, init?: RequestInit) => Promise<Response>,
  signal: AbortSignal,
  observability?: PluginContext["observability"],
): PluginContext {
  return {
    signal,
    observability,
    network: {
      async fetch(url, init = {}) {
        await observability?.recordRequest(init.headers, init.body);
        const res = await customFetch(url, {
          method: init.method ?? "GET",
          headers: init.headers,
          body: init.body,
          signal,
        });
        await observability?.recordResponseHeaders(res.status);
        const headers: Record<string, string> = {};
        res.headers.forEach((v, k) => {
          headers[k.toLowerCase()] = v;
        });
        const body = await res.text();
        if (body) await observability?.recordResponseChunk(body);
        return { status: res.status, headers, body };
      },
      async stream(url, init = {}): Promise<NetworkEventStream> {
        await observability?.recordRequest(init.headers, init.body);
        const res = await customFetch(url, {
          method: init.method ?? "POST",
          headers: init.headers,
          body: init.body,
          signal,
        });
        await observability?.recordResponseHeaders(res.status);
        const headers: Record<string, string> = {};
        res.headers.forEach((v, k) => {
          headers[k.toLowerCase()] = v;
        });
        return {
          status: res.status,
          headers,
          lines: responseLines(
            res.body,
            observability ? (chunk) => observability.recordResponseChunk(chunk) : undefined,
          ),
        };
      },
    },
  };
}

export function buildProviderSupport(args: {
  providerId: string;
  rawProviderId: string;
  displayName: string;
  providerType: "openai" | "anthropic";
  resourceType: string;
  defaultNpm: string;
  defaultApi: string;
  cfgProvider: Record<string, unknown>;
  cfgOptions: Record<string, unknown>;
  authHook: OpenCodeAuthHook;
  providerHook?: OpenCodeHooks["provider"];
  chatHeadersHook?: OpenCodeHooks["chat.headers"];
  authUpdateListeners: Map<string, (body: Record<string, unknown>) => void>;
}): ProviderSupport {
  const {
    providerId,
    rawProviderId,
    displayName,
    providerType,
    resourceType,
    defaultNpm,
    defaultApi,
    cfgProvider,
    cfgOptions,
    authHook,
    providerHook,
    chatHeadersHook,
    authUpdateListeners,
  } = args;

  async function run(input: ImageInvokeInput, output: null, context: PluginContext): Promise<ImageResult>;
  async function run(input: ProviderInvokeInput, output: ProviderOutput, context: PluginContext): Promise<ProviderResult>;
  async function run({ model, resource, request, defaultHeaders }: ImageInvokeInput | ProviderInvokeInput,
      output: ProviderOutput | null, context: PluginContext): Promise<ImageResult | ProviderResult> {
      let authData = resource ? { ...(asRecord(resource.privateData) ?? {}) } : {};
      let authMutated = false;

      authUpdateListeners.set(rawProviderId, (body) => {
        authData = { ...authData, ...body };
        authMutated = true;
      });

      try {
        if (typeof authHook.refresh === "function" && authData.type === "oauth") {
          const lead = typeof authHook.refreshLead === "number" ? authHook.refreshLead : 60_000;
          const expires = typeof authData.expires === "number" ? authData.expires : 0;
          if (expires > 0 && Date.now() >= expires - lead) {
            const refreshed = await authHook.refresh(authData);
            if (refreshed && typeof refreshed === "object") {
              authData = { ...authData, ...refreshed };
              authMutated = true;
            }
          }
        }

        const getAuth = async () => authData;
        const loaded = typeof authHook.loader === "function"
          ? (await authHook.loader(getAuth, cfgProvider)) ?? {}
          : {};

        const modelPrivate = asRecord(model.privateData) ?? {};
        const effectiveNpm = typeof modelPrivate.npm === "string" && modelPrivate.npm
          ? modelPrivate.npm
          : defaultNpm;
        const rawBaseUrl = (typeof loaded.baseURL === "string" && loaded.baseURL) ||
          (typeof modelPrivate.url === "string" && modelPrivate.url) ||
          defaultApi;
        const baseUrl = rawBaseUrl.replace(/\/+$/, "");
        const headers: Record<string, string> = {};
        const cfgHeaders = asRecord(cfgOptions.headers);
        if (cfgHeaders) {
          for (const [k, v] of Object.entries(cfgHeaders)) {
            if (typeof v === "string") headers[k] = v;
          }
        }
        const loadedHeaders = asRecord(loaded.headers);
        if (loadedHeaders) {
          for (const [k, v] of Object.entries(loadedHeaders)) {
            if (typeof v === "string") headers[k] = v;
          }
        }
        const apiKey = typeof loaded.apiKey === "string" && loaded.apiKey
          ? loaded.apiKey
          : (typeof authData.key === "string" ? authData.key : "");

        if (chatHeadersHook) {
          try {
            await chatHeadersHook(
              {
                model: { id: model.id, providerID: rawProviderId },
                provider: { info: { id: rawProviderId } },
                sessionID: "cacheKey" in request ? request.cacheKey ?? undefined : undefined,
              },
              { headers },
            );
          } catch {
            // Optional header hook should not abort requests.
          }
        }
        if ("reasoning" in request && request.reasoning.effort) {
          headers["x-magpie-effort"] = request.reasoning.effort;
        }
        if (defaultHeaders) {
          for (const [k, v] of Object.entries(defaultHeaders)) {
            if (typeof v !== "string") continue;
            const lower = k.toLowerCase();
            if (
              lower === "authorization" ||
              lower === "x-api-key" ||
              lower === "x-goog-api-key" ||
              lower === "proxy-authorization" ||
              lower === "content-type" ||
              lower === "content-length" ||
              lower === "host" ||
              lower === "connection" ||
              lower === "transfer-encoding"
            ) {
              continue;
            }
            for (const existing of Object.keys(headers)) {
              if (existing.toLowerCase() === lower) delete headers[existing];
            }
            headers[k] = v;
          }
        }

        const fetchImpl = typeof loaded.fetch === "function"
          ? loaded.fetch
          : (url: RequestInfo | URL, init?: RequestInit) => globalThis.fetch(url, init);
        const directContext = makeDirectFetchContext(
          fetchImpl,
          context.signal,
          context.observability,
        );

        if ("prompt" in request) {
          if (effectiveNpm.includes("anthropic")) throw new Error("Images endpoint unavailable");
          const url = new URL(baseUrl);
          const path = url.pathname.replace(/\/+$/, "").replace(/\/(chat\/completions|responses)$/, "");
          if (!path.endsWith("/images/generations")) {
            url.pathname = (path || "/v1") + "/images/generations";
          }
          const auth = new Headers(headers);
          if (apiKey && !auth.has("authorization")) auth.set("authorization", "Bearer " + apiKey);
          auth.set("content-type", "application/json");
          const response = await fetchImpl(url.toString(), {
            method: "POST", headers: Object.fromEntries(auth), signal: context.signal, redirect: "error",
            body: JSON.stringify({ model: model.id, prompt: request.prompt, size: request.size, n: 1 }),
          });
          if (!response.ok) throw new ChatHttpError(response.status, "Image service rejected request");
          const data = (await response.json()).data;
          if (!Array.isArray(data) || data.length !== 1 || typeof data[0]?.b64_json !== "string") {
            throw new Error("Expected one Base64 PNG");
          }
          return { status: "completed", b64_json: data[0].b64_json,
            ...(authMutated ? { patch: { privateData: asJson(authData) } } : {}) };
        }
        if (!output) throw new Error("Missing provider output");
        if (effectiveNpm.includes("anthropic")) {
          if (apiKey && !headers["x-api-key"]) headers["x-api-key"] = apiKey;
          const url = baseUrl.endsWith("/messages") ? baseUrl : `${baseUrl}/messages`;
          await streamAnthropicMessages(
            { url, model: model.id, request, headers },
            output,
            directContext,
          );
        } else if (effectiveNpm === "@ai-sdk/openai") {
          if (apiKey && !headers.authorization) headers.authorization = `Bearer ${apiKey}`;
          const url = baseUrl.endsWith("/responses") ? baseUrl : `${baseUrl}/responses`;
          await streamOpenAiResponses(
            { url, model: model.id, request, headers },
            output,
            directContext,
          );
        } else {
          if (apiKey && !headers.authorization) headers.authorization = `Bearer ${apiKey}`;
          const url = baseUrl.endsWith("/chat/completions")
            ? baseUrl
            : `${baseUrl}/chat/completions`;
          await streamOpenAiChat(
            { url, model: model.id, request, headers },
            output,
            directContext,
          );
        }

        return authMutated
          ? { status: "completed", patch: { privateData: asJson(authData), state: { status: "ready" } } }
          : { status: "completed" };
      } catch (error) {
        const message = error instanceof Error ? error.message : String(error);
        const status = (error instanceof AnthropicHttpError ||
            error instanceof ChatHttpError ||
            error instanceof ResponsesHttpError)
          ? error.status
          : null;
        if (status === 401 || status === 403) {
          return {
            status: "resource-error",
            message,
            patch: {
              ...(authMutated ? { privateData: asJson(authData) } : {}),
              state: { status: "invalid", message },
            },
          };
        }
        if (status === 429) {
          return {
            status: "resource-error", httpStatus: 429,
            message,
            patch: {
              ...(authMutated ? { privateData: asJson(authData) } : {}),
              state: { status: "cooling", retryAtMs: Date.now() + 60_000, message },
            },
          };
        }
        if (status === 502 || status === 503 || status === 504) {
          return { status: "upstream-error", httpStatus: status, message,
            ...(authMutated ? { patch: { privateData: asJson(authData) } } : {}) };
        }
        return {
          status: "request-error",
          message,
          ...(authMutated ? { patch: { privateData: asJson(authData) } } : {}),
        };
      } finally {
        authUpdateListeners.delete(rawProviderId);
      }
  }

  return {
    id: providerId,
    displayName,
    description: {
      "zh-CN": `OpenCode 社区插件提供商 (${rawProviderId})`,
      "en-US": `OpenCode community provider (${rawProviderId})`,
    },
    providerType,
    resourceType,
    models: {
      async list({ resource }) {
        const authData = resource ? (asRecord(resource.privateData) ?? undefined) : undefined;
        let discovered: unknown = null;
        if (typeof providerHook?.models === "function") {
          try {
            discovered = await providerHook.models(cfgProvider, { auth: authData });
          } catch {
            discovered = null;
          }
        }
        if (!discovered && typeof authHook.models === "function") {
          try {
            discovered = await authHook.models(async () => authData, cfgProvider);
          } catch {
            discovered = null;
          }
        }
        const live = normalizeModels(discovered, defaultNpm, defaultApi);
        if (live.length > 0) return live;
        const staticModels = normalizeModels(cfgProvider.models, defaultNpm, defaultApi);
        if (staticModels.length > 0) return staticModels;
        throw new Error(`No models discovered for OpenCode provider '${rawProviderId}'`);
      },
    },
    ...(providerType === "openai" ? {
      generateImage: (input: ImageInvokeInput, context: PluginContext) => run(input, null, context),
    } : {}),
    invoke: (input, output, context) => run(input, output, context),
  };
}
