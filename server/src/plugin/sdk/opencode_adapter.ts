import type { JsonValue, LocalizedText, NetworkEventStream, PluginContext, ProviderPluginDefinition } from "./plugin.ts";
import type { ModelDefinition } from "./model.ts";
import type { ProviderSupport } from "./provider.ts";
import type {
  FormAddField,
  FormAddMethod,
  OAuth2AddMethod,
  ResourceAddMethod,
  ResourceDraft,
  ResourceMetric,
  ResourcePatch,
  ResourceSnapshot,
  ResourceSupport,
} from "./resource.ts";
import { HttpError as AnthropicHttpError, streamAnthropicMessages } from "./protocol/anthropic_messages.ts";
import { HttpError as ChatHttpError, streamOpenAiChat } from "./protocol/openai_chat.ts";
import { HttpError as ResponsesHttpError, streamOpenAiResponses } from "./protocol/openai_responses.ts";

type OpenCodeAuthResult = {
  type: "success" | "failed";
  key?: string;
  access?: string;
  refresh?: string;
  expires?: number;
  error?: string;
  [k: string]: unknown;
};

type OpenCodePromptOption = {
  label?: string;
  labels?: Record<string, string>;
  value: string;
  hint?: string;
  hints?: Record<string, string>;
};

type OpenCodePrompt = {
  type?: "text" | "password" | "select";
  key: string;
  message?: string;
  messages?: Record<string, string>;
  placeholder?: string;
  placeholders?: Record<string, string>;
  required?: boolean;
  options?: OpenCodePromptOption[];
  condition?: (inputs: Record<string, string>) => boolean;
  validate?: (value: string) => string | undefined;
};

type OpenCodeAuthMethod = {
  type: "oauth" | "api";
  label?: string;
  labels?: Record<string, string>;
  keyless?: boolean;
  prompts?: OpenCodePrompt[];
  authorize?: (inputs?: Record<string, unknown>) => Promise<{
    type?: "success" | "failed";
    key?: string;
    access?: string;
    refresh?: string;
    expires?: number;
    error?: string;
    url?: string;
    instructions?: string;
    method?: "auto" | "code";
    callback?: (code?: string) => Promise<OpenCodeAuthResult>;
    [k: string]: unknown;
  }>;
};

type OpenCodeHooks = {
  config?: (cfg: Record<string, unknown>) => Promise<void> | void;
  "chat.headers"?: (
    input: Record<string, unknown>,
    output: { headers: Record<string, string> },
  ) => Promise<void> | void;
  provider?: {
    id?: string;
    models?: (
      provider: Record<string, unknown>,
      ctx: { auth?: Record<string, unknown> },
    ) => Promise<Record<string, unknown>> | Record<string, unknown>;
  };
  auth?: {
    provider?: string;
    refreshLead?: number;
    refresh?: (auth: Record<string, unknown>) => Promise<Record<string, unknown> | undefined>;
    loader?: (
      getAuth: () => Promise<Record<string, unknown> | undefined>,
      provider?: Record<string, unknown>,
    ) => Promise<{
      apiKey?: string;
      baseURL?: string;
      headers?: Record<string, string>;
      fetch?: (input: RequestInfo | URL, init?: RequestInit) => Promise<Response>;
      [k: string]: unknown;
    }>;
    models?: (
      getAuth: () => Promise<Record<string, unknown> | undefined>,
      provider?: Record<string, unknown>,
    ) => Promise<Record<string, unknown> | unknown[]>;
    usage?: (
      getAuth: () => Promise<Record<string, unknown> | undefined>,
    ) => Promise<Record<string, unknown> | undefined>;
    methods?: OpenCodeAuthMethod[];
    import?: (texts: string[], opts?: { signal?: AbortSignal }) => Promise<unknown>;
  };
};

type PendingOAuth = {
  status: "pending" | "completed" | "failed";
  resources?: ResourceDraft[];
  message?: string;
  inputMode?: "code";
  callbackFn?: (code?: string) => Promise<OpenCodeAuthResult>;
};

const pendingOAuth = new Map<string, PendingOAuth>();

function sanitizeId(raw: string, fallback: string): string {
  const cleaned = raw
    .toLowerCase()
    .replace(/[^a-z0-9._-]+/g, "-")
    .replace(/^[._-]+|[._-]+$/g, "")
    .replace(/[._-]{2,}/g, "-");
  return /^[a-z0-9]+(?:[._-][a-z0-9]+)*$/.test(cleaned) ? cleaned : fallback;
}

function asRecord(value: unknown): Record<string, unknown> | null {
  return value !== null && typeof value === "object" && !Array.isArray(value)
    ? value as Record<string, unknown>
    : null;
}

function asJson(value: unknown): JsonValue {
  return JSON.parse(JSON.stringify(value ?? null)) as JsonValue;
}

function localized(en?: string, map?: Record<string, string>, fallback = ""): LocalizedText {
  const zh = map?.zh ?? map?.["zh-CN"];
  const enText = en ?? map?.en ?? map?.["en-US"] ?? fallback;
  if (zh) return { "zh-CN": zh, "en-US": enText || zh };
  return enText || fallback;
}

function extractUserCode(instructions?: string): string {
  if (!instructions) return "";
  const match = instructions.match(/\b([A-Z0-9]{4,5}-[A-Z0-9]{4,5})\b/) ??
    instructions.match(/code[:\s]+([A-Z0-9-]{4,16})/i);
  return match ? match[1] : "";
}

function authToDraft(providerId: string, raw: Record<string, unknown>): ResourceDraft {
  const type = raw.type === "oauth" || raw.access ? "oauth" : "api";
  const cleaned: Record<string, unknown> = { ...raw, type };
  delete cleaned.error;
  const candidateKey =
    (typeof cleaned.email === "string" && cleaned.email.trim()) ||
    (typeof cleaned.accountId === "string" && cleaned.accountId.trim()) ||
    (typeof cleaned.uid === "string" && cleaned.uid.trim()) ||
    (typeof cleaned.userId === "string" && cleaned.userId.trim()) ||
    (typeof cleaned.name === "string" && cleaned.name.trim()) ||
    (typeof cleaned.key === "string" && cleaned.key.trim() ? `key-${cleaned.key.slice(-8)}` : "") ||
    (typeof cleaned.access === "string" && cleaned.access.trim() ? `oauth-${cleaned.access.slice(-8)}` : "") ||
    `${providerId}-${crypto.randomUUID().slice(0, 8)}`;
  return {
    key: candidateKey,
    privateData: asJson(cleaned),
    state: { status: "ready" },
  };
}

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
    const maxOutputTokens = typeof limit?.output === "number" && Number.isFinite(limit.output) && limit.output > 0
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

async function* responseLines(body: ReadableStream<Uint8Array> | null): AsyncGenerator<string> {
  if (!body) return;
  const reader = body.pipeThrough(new TextDecoderStream()).getReader();
  let buffer = "";
  try {
    for (;;) {
      const { value, done } = await reader.read();
      if (done) break;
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
): PluginContext {
  return {
    signal,
    network: {
      async fetch(url, init = {}) {
        const res = await customFetch(url, {
          method: init.method ?? "GET",
          headers: init.headers,
          body: init.body,
          signal,
        });
        const headers: Record<string, string> = {};
        res.headers.forEach((v, k) => {
          headers[k.toLowerCase()] = v;
        });
        return {
          status: res.status,
          headers,
          body: await res.text(),
        };
      },
      async stream(url, init = {}): Promise<NetworkEventStream> {
        const res = await customFetch(url, {
          method: init.method ?? "POST",
          headers: init.headers,
          body: init.body,
          signal,
        });
        const headers: Record<string, string> = {};
        res.headers.forEach((v, k) => {
          headers[k.toLowerCase()] = v;
        });
        return {
          status: res.status,
          headers,
          lines: responseLines(res.body),
        };
      },
    },
  };
}

function createShellShim(cwd: string) {
  return function shell(strings: TemplateStringsArray, ...values: unknown[]) {
    let cmd = "";
    for (let i = 0; i < strings.length; i++) {
      cmd += strings[i];
      if (i < values.length) cmd += String(values[i] ?? "");
    }
    const run = async () => {
      const shellBin = Deno.build.os === "windows" ? "cmd" : "/bin/sh";
      const shellArgs = Deno.build.os === "windows" ? ["/C", cmd] : ["-c", cmd];
      const command = new Deno.Command(shellBin, {
        args: shellArgs,
        cwd,
        stdout: "piped",
        stderr: "piped",
      });
      const out = await command.output();
      const stdout = new TextDecoder().decode(out.stdout);
      const stderr = new TextDecoder().decode(out.stderr);
      return {
        exitCode: out.code,
        stdout: out.stdout,
        stderr: out.stderr,
        text: () => stdout,
        json: () => JSON.parse(stdout),
        quiet: () => ({ exitCode: out.code, stdout: out.stdout, stderr: out.stderr, text: () => stdout }),
        nothrow: () => ({ exitCode: out.code, stdout: out.stdout, stderr: out.stderr, text: () => stdout }),
      };
    };
    const promise = run();
    return Object.assign(promise, {
      quiet: () => promise,
      nothrow: () => promise,
      text: async () => (await promise).text(),
    });
  };
}

function usageMetricsFromObject(usage: Record<string, unknown>): ResourceMetric[] {
  const metrics: ResourceMetric[] = [];
  const windows = Array.isArray(usage.windows) ? usage.windows : [];
  for (let i = 0; i < windows.length; i++) {
    const win = asRecord(windows[i]);
    if (!win) continue;
    const label = typeof win.label === "string" ? win.label : `Window ${i + 1}`;
    const used = typeof win.usedPercent === "number" ? win.usedPercent : null;
    const remaining = typeof win.remainingPercent === "number"
      ? win.remainingPercent
      : used !== null
      ? Math.max(0, Math.min(100, 100 - used))
      : null;
    if (remaining !== null) {
      metrics.push({
        id: `window-${i}`,
        label,
        unit: "percent",
        value: Math.round(remaining * 10) / 10,
        resetAtMs: typeof win.resetsAt === "number" ? win.resetsAt : undefined,
      });
    }
  }
  if (typeof usage.remaining === "number" && Number.isFinite(usage.remaining)) {
    metrics.push({
      id: "remaining",
      label: { "zh-CN": "剩余额度", "en-US": "Remaining" },
      unit: "count",
      value: usage.remaining,
    });
  }
  return metrics;
}

function readPackageOptions(dataDir: string): Record<string, unknown> {
  try {
    const raw = Deno.readTextFileSync(`${dataDir}/package.json`);
    const pkg = asRecord(JSON.parse(raw));
    const magpie = asRecord(pkg?.magpie);
    return asRecord(magpie?.options) ?? {};
  } catch {
    return {};
  }
}

function promptToFormField(prompt: OpenCodePrompt): FormAddField {
  const kind = prompt.type === "password" || prompt.type === "select" ? prompt.type : "text";
  const options = kind === "select"
    ? (prompt.options ?? []).map((opt) => ({
      value: String(opt.value),
      label: localized(opt.label ?? opt.value, opt.labels, opt.value),
      hint: opt.hint || opt.hints ? localized(opt.hint, opt.hints) : undefined,
    }))
    : undefined;
  return {
    key: prompt.key,
    kind,
    label: localized(prompt.message ?? prompt.key, prompt.messages, prompt.key),
    placeholder: prompt.placeholder || prompt.placeholders
      ? localized(prompt.placeholder, prompt.placeholders)
      : undefined,
    required: prompt.required !== false,
    defaultValue: options?.[0]?.value,
    options,
  };
}

function buildApiFormMethod(
  providerId: string,
  method: OpenCodeAuthMethod,
  index: number,
): FormAddMethod {
  const methodId = sanitizeId(`api-${index + 1}`, `api-${index + 1}`);
  const prompts = Array.isArray(method.prompts) ? method.prompts : [];
  const fields: FormAddField[] = prompts.map(promptToFormField);
  const hasKeyField = fields.some((f) => f.key === "key" || f.key === "apiKey");
  if (!method.keyless && !hasKeyField) {
    fields.unshift({
      key: "key",
      kind: "password",
      label: { "zh-CN": "API Key", "en-US": "API Key" },
      placeholder: { "zh-CN": "输入 API Key", "en-US": "Enter API key" },
      required: true,
    });
  }

  return {
    type: "form",
    id: methodId,
    displayName: localized(method.label ?? "API Key", method.labels, "API Key"),
    fields,
    async submit(values) {
      const normalized: Record<string, string> = {};
      for (const [k, v] of Object.entries(values ?? {})) {
        normalized[k] = typeof v === "string" ? v.trim() : String(v ?? "").trim();
      }
      for (const prompt of prompts) {
        if (typeof prompt.condition === "function" && !prompt.condition(normalized)) continue;
        const val = normalized[prompt.key] ?? "";
        if (prompt.required !== false && !val) {
          throw new Error(`${prompt.message ?? prompt.key} is required`);
        }
        if (typeof prompt.validate === "function") {
          const err = prompt.validate(val);
          if (typeof err === "string" && err.trim()) throw new Error(err);
        }
      }
      if (typeof method.authorize === "function") {
        const result = await method.authorize(normalized);
        if (!result || result.type === "failed") {
          throw new Error(
            typeof result?.error === "string" && result.error.trim()
              ? result.error
              : "Authorization failed",
          );
        }
        return [authToDraft(providerId, { ...normalized, ...result })];
      }
      const key = normalized.key || normalized.apiKey || "";
      if (!key) throw new Error("API key is required");
      return [authToDraft(providerId, { ...normalized, type: "api", key })];
    },
  };
}

function buildOAuthMethod(
  providerId: string,
  method: OpenCodeAuthMethod,
  index: number,
): OAuth2AddMethod {
  const methodId = sanitizeId(`oauth-${index + 1}`, `oauth-${index + 1}`);
  const prompts = Array.isArray(method.prompts) ? method.prompts : [];
  const fields: FormAddField[] = prompts.map((prompt) => {
    const field = promptToFormField(prompt);
    // 带 condition 的字段（如 Copilot 的企业域名）在通用表单里标为非必填，
    // 提交时由下方 condition(merged) 精确校验。
    if (typeof prompt.condition === "function") {
      field.required = false;
    }
    return field;
  });
  const defaultInputs: Record<string, string> = {};
  for (const prompt of prompts) {
    if (prompt.type === "select" && prompt.options?.[0]?.value) {
      defaultInputs[prompt.key] = prompt.options[0].value;
    }
  }
  return {
    type: "oauth2.0",
    id: methodId,
    displayName: localized(method.label ?? "Sign in", method.labels, "Sign in"),
    fields: fields.length > 0 ? fields : undefined,
    async begin(_ctx, values) {
      const merged: Record<string, string> = { ...defaultInputs };
      for (const [k, v] of Object.entries(values ?? {})) {
        merged[k] = typeof v === "string" ? v.trim() : String(v ?? "").trim();
      }
      for (const prompt of prompts) {
        if (typeof prompt.condition === "function" && !prompt.condition(merged)) continue;
        const val = merged[prompt.key] ?? "";
        if (prompt.required !== false && !val) {
          throw new Error(`${prompt.message ?? prompt.key} 不能为空`);
        }
        if (typeof prompt.validate === "function") {
          const err = prompt.validate(val);
          if (typeof err === "string" && err.trim()) throw new Error(err);
        }
      }

      const authFlow = await method.authorize!(merged);
      if (!authFlow || authFlow.type === "failed") {
        throw new Error(
          typeof authFlow?.error === "string" && authFlow.error.trim()
            ? authFlow.error
            : "授权启动失败",
        );
      }

      const token = crypto.randomUUID();
      const instructions = typeof authFlow.instructions === "string" && authFlow.instructions.trim()
        ? authFlow.instructions.trim()
        : undefined;
      const url = typeof authFlow.url === "string" ? authFlow.url.trim() : "";

      if (authFlow.type === "success") {
        pendingOAuth.set(token, {
          status: "completed",
          resources: [authToDraft(providerId, authFlow as Record<string, unknown>)],
        });
        return {
          session: { token },
          verificationUrl: url,
          verificationUrlComplete: url || undefined,
          instructions,
          expiresAtMs: Date.now() + 10 * 60 * 1000,
          pollIntervalMs: 1000,
        };
      }

      if (authFlow.method === "code" && typeof authFlow.callback === "function") {
        pendingOAuth.set(token, {
          status: "pending",
          inputMode: "code",
          callbackFn: authFlow.callback,
        });
        return {
          session: { token },
          userCode: extractUserCode(instructions),
          verificationUrl: url,
          verificationUrlComplete: url || undefined,
          instructions,
          inputMode: "code",
          expiresAtMs: Date.now() + 10 * 60 * 1000,
          pollIntervalMs: 1500,
        };
      }

      const tracker: PendingOAuth = { status: "pending" };
      pendingOAuth.set(token, tracker);
      if (typeof authFlow.callback === "function") {
        void authFlow.callback().then((res) => {
          if (res?.type === "success") {
            tracker.status = "completed";
            tracker.resources = [authToDraft(providerId, res as Record<string, unknown>)];
          } else {
            tracker.status = "failed";
            tracker.message = typeof res?.error === "string" && res.error.trim()
              ? res.error
              : "Authorization failed";
          }
        }).catch((err) => {
          tracker.status = "failed";
          tracker.message = err instanceof Error ? err.message : String(err);
        });
      } else {
        tracker.status = "failed";
        tracker.message = typeof authFlow.error === "string" && authFlow.error.trim()
          ? authFlow.error
          : "OAuth method did not provide a callback handler";
      }

      return {
        session: { token },
        userCode: extractUserCode(instructions),
        verificationUrl: url,
        verificationUrlComplete: url || undefined,
        instructions,
        expiresAtMs: Date.now() + 10 * 60 * 1000,
        pollIntervalMs: url ? 1500 : 1000,
      };
    },
    async poll(session, _ctx, code) {
      const token = asRecord(session)?.token;
      if (typeof token !== "string") {
        return { status: "failed", message: "Invalid OAuth session" };
      }
      const tracker = pendingOAuth.get(token);
      if (!tracker) {
        return { status: "failed", message: "OAuth session expired" };
      }
      if (tracker.inputMode === "code") {
        const trimmed = typeof code === "string" ? code.trim() : "";
        if (!trimmed) {
          return { status: "pending" };
        }
        try {
          const res = await tracker.callbackFn!(trimmed);
          if (res?.type === "success") {
            pendingOAuth.delete(token);
            return {
              status: "completed",
              resources: [authToDraft(providerId, res as Record<string, unknown>)],
            };
          }
          // 保留会话，允许用户输错验证码后直接修改重试。
          return {
            status: "failed",
            message: typeof res?.error === "string" && res.error.trim()
              ? res.error
              : "验证失败，请检查后重试",
          };
        } catch (err) {
          return {
            status: "failed",
            message: err instanceof Error ? err.message : String(err),
          };
        }
      }
      if (tracker.status === "pending") {
        return { status: "pending" };
      }
      pendingOAuth.delete(token);
      if (tracker.status === "completed" && tracker.resources) {
        return { status: "completed", resources: tracker.resources };
      }
      return { status: "failed", message: tracker.message ?? "Authorization failed" };
    },
  };
}

export async function loadOpenCodePlugin(
  entryUrl: string,
  dataDir: string,
): Promise<ProviderPluginDefinition> {
  const mod = await import(entryUrl) as Record<string, unknown>;
  const authUpdateListeners = new Map<string, (body: Record<string, unknown>) => void>();
  const defaultOptions = readPackageOptions(dataDir);

  const input = {
    directory: dataDir,
    worktree: dataDir,
    project: { id: "crbyok", worktree: dataDir },
    $: createShellShim(dataDir),
    magpie: {
      version: "crbyok-compat",
      option: (key: string) => defaultOptions[key],
      log: () => {},
    },
    client: {
      auth: {
        set: async (args: { path?: { id?: string }; body?: Record<string, unknown> }) => {
          const id = args?.path?.id;
          if (id && args.body) {
            authUpdateListeners.get(id)?.(args.body);
          }
          return { data: true };
        },
      },
      tui: {
        showToast: async () => ({ data: true }),
      },
      app: {
        log: async () => ({ data: true }),
      },
      config: {
        get: async () => ({ data: {} }),
      },
    },
  };

  const candidates: Array<[string, (input: unknown) => Promise<unknown> | unknown]> = [];
  for (const [exportName, exported] of Object.entries(mod)) {
    if (exportName.startsWith("_")) continue;
    if (typeof exported === "function") {
      candidates.push([exportName, exported as (input: unknown) => Promise<unknown> | unknown]);
    } else if (exportName === "default" && asRecord(exported)) {
      for (const [subName, subVal] of Object.entries(asRecord(exported)!)) {
        if (!subName.startsWith("_") && typeof subVal === "function") {
          candidates.push([subName, subVal as (input: unknown) => Promise<unknown> | unknown]);
        }
      }
    }
  }

  const providers: ProviderSupport[] = [];
  const resources: ResourceSupport[] = [];
  const seenProviderIds = new Set<string>();

  for (const [exportName, fn] of candidates) {
    let hooks: OpenCodeHooks | null = null;
    try {
      const candidate = await fn(input);
      hooks = asRecord(candidate) as OpenCodeHooks | null;
    } catch {
      continue;
    }
    if (!hooks?.auth) continue;

    const syntheticConfig: { provider?: Record<string, Record<string, unknown>> } = { provider: {} };
    try {
      await hooks.config?.(syntheticConfig);
    } catch {
      // Optional config errors shouldn't block provider registration.
    }

    const rawProviderId = hooks.auth.provider || hooks.provider?.id || exportName;
    const providerId = sanitizeId(rawProviderId, `provider-${providers.length + 1}`);
    if (seenProviderIds.has(providerId)) continue;
    seenProviderIds.add(providerId);

    const cfgProvider = asRecord(syntheticConfig.provider?.[rawProviderId]) ??
      asRecord(Object.values(syntheticConfig.provider ?? {})[0]) ??
      {};
    const cfgOptions = asRecord(cfgProvider.options) ?? {};
    const displayName = typeof cfgProvider.name === "string" && cfgProvider.name.trim()
      ? cfgProvider.name.trim()
      : rawProviderId;
    const defaultNpm = typeof cfgProvider.npm === "string" ? cfgProvider.npm : "@ai-sdk/openai-compatible";
    const defaultApi = (typeof cfgProvider.api === "string" && cfgProvider.api) ||
      (typeof cfgOptions.baseURL === "string" ? cfgOptions.baseURL : "");
    const providerType = defaultNpm.includes("anthropic") ? "anthropic" : "openai";
    const resourceType = sanitizeId(`${providerId}-account`, `account-${providers.length + 1}`);
    const authHook = hooks.auth;
    const providerHook = hooks.provider;
    const chatHeadersHook = hooks["chat.headers"];

    const addMethods: ResourceAddMethod[] = [];
    for (let i = 0; i < (authHook.methods ?? []).length; i++) {
      const method = authHook.methods![i];
      if (method.type === "oauth" && typeof method.authorize === "function") {
        addMethods.push(buildOAuthMethod(providerId, method, i));
      } else if (method.type === "api") {
        addMethods.push(buildApiFormMethod(providerId, method, i));
      }
    }

    const resourceSupport: ResourceSupport = {
      type: resourceType,
      displayName: {
        "zh-CN": `${displayName} 账号 / 密钥`,
        "en-US": `${displayName} Accounts / Keys`,
      },
      add: addMethods,
      import: {
        displayName: {
          "zh-CN": "导入账号或 API Key",
          "en-US": "Import Account or API Key",
        },
        description: {
          "zh-CN": "支持导入 JSON 账号凭证，或包含 API Key 的文本文件",
          "en-US": "Import JSON credential files or a text file containing an API key",
        },
        accept: [".json", ".txt"],
        multiple: true,
        async parse(files, context) {
          const drafts: ResourceDraft[] = [];
          const warnings: string[] = [];

          if (typeof authHook.import === "function") {
            try {
              const imported = await authHook.import(
                files.map((f) => f.content),
                { signal: context.signal },
              );
              const list = Array.isArray(imported)
                ? imported
                : Array.isArray(asRecord(imported)?.accounts)
                ? (asRecord(imported)!.accounts as unknown[])
                : [];
              for (const item of list) {
                const obj = asRecord(item);
                if (obj) drafts.push(authToDraft(providerId, obj));
              }
              if (drafts.length > 0) return { resources: drafts, warnings };
            } catch {
              // Fall back to generic JSON / plain API key parsing.
            }
          }

          for (const file of files) {
            const trimmed = file.content.trim();
            if (!trimmed) continue;
            try {
              const parsed = JSON.parse(trimmed);
              const items = Array.isArray(parsed)
                ? parsed
                : Array.isArray(asRecord(parsed)?.accounts)
                ? (asRecord(parsed)!.accounts as unknown[])
                : [parsed];
              for (const item of items) {
                const obj = asRecord(item);
                if (!obj) continue;
                if (typeof obj.apiKey === "string" && !obj.key) {
                  drafts.push(authToDraft(providerId, { ...obj, type: "api", key: obj.apiKey }));
                } else if (typeof obj.key === "string" || typeof obj.access === "string" || typeof obj.token === "string") {
                  const normalized = { ...obj };
                  if (typeof normalized.token === "string" && !normalized.key && !normalized.access) {
                    normalized.key = normalized.token;
                  }
                  drafts.push(authToDraft(providerId, normalized));
                }
              }
            } catch {
              const firstLine = trimmed.split(/\r?\n/)[0]?.trim();
              if (firstLine) {
                drafts.push(authToDraft(providerId, { type: "api", key: firstLine, name: file.name }));
              } else {
                warnings.push(`${file.name}: empty content`);
              }
            }
          }
          return { resources: drafts, warnings };
        },
      },
      present(resource: ResourceSnapshot) {
        const data = asRecord(resource.privateData) ?? {};
        const name =
          (typeof data.email === "string" && data.email.trim()) ||
          (typeof data.name === "string" && data.name.trim()) ||
          (typeof data.accountId === "string" && data.accountId.trim()) ||
          (typeof data.userId === "string" && data.userId.trim()) ||
          resource.key;
        const usage = asRecord(data._crbyokUsage);
        const plan = typeof usage?.plan === "string" ? usage.plan : undefined;
        return {
          displayName: name,
          description: plan ?? (data.type === "api" ? "API Key" : "OAuth"),
          metrics: usage ? usageMetricsFromObject(usage) : [],
        };
      },
      refresh: (typeof authHook.usage === "function" || typeof authHook.refresh === "function")
        ? async (resource: ResourceSnapshot): Promise<ResourcePatch> => {
          let current = { ...(asRecord(resource.privateData) ?? {}) };
          if (typeof authHook.refresh === "function" && current.type === "oauth") {
            const refreshed = await authHook.refresh(current);
            if (refreshed && typeof refreshed === "object") {
              current = { ...current, ...refreshed };
            }
          }
          if (typeof authHook.usage === "function") {
            const usage = await authHook.usage(async () => current);
            if (usage && typeof usage === "object") {
              if (usage.signIn === "expired") {
                return {
                  privateData: asJson(current),
                  state: {
                    status: "invalid",
                    message: typeof usage.error === "string" ? usage.error : "Sign-in expired",
                  },
                };
              }
              current._crbyokUsage = usage;
              if (typeof usage.user === "string" && usage.user.trim()) {
                current.name = usage.user.trim();
              }
            }
          }
          return {
            privateData: asJson(current),
            state: { status: "ready" },
          };
        }
        : undefined,
    };

    const providerSupport: ProviderSupport = {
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
      async invoke({ model, resource, request }, output, context) {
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
                  sessionID: request.cacheKey ?? undefined,
                },
                { headers },
              );
            } catch {
              // Optional header hook should not abort requests.
            }
          }
          if (request.reasoning.effort) {
            headers["x-magpie-effort"] = request.reasoning.effort;
          }

          const fetchImpl = typeof loaded.fetch === "function"
            ? loaded.fetch
            : (url: RequestInfo | URL, init?: RequestInit) => globalThis.fetch(url, init);
          const directContext = makeDirectFetchContext(fetchImpl, context.signal);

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
              status: "resource-error",
              message,
              patch: {
                ...(authMutated ? { privateData: asJson(authData) } : {}),
                state: { status: "cooling", retryAtMs: Date.now() + 60_000, message },
              },
            };
          }
          return {
            status: "request-error",
            message,
            ...(authMutated ? { patch: { privateData: asJson(authData) } } : {}),
          };
        } finally {
          authUpdateListeners.delete(rawProviderId);
        }
      },
    };

    providers.push(providerSupport);
    resources.push(resourceSupport);
  }

  if (providers.length === 0) {
    throw new Error("OpenCode plugin module exported no auth provider plugins");
  }
  return { providers, resources };
}
