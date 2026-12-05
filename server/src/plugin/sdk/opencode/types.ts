import type { JsonValue, LocalizedText } from "../plugin.ts";
import type { ResourceDraft } from "../resource.ts";

export type OpenCodeAuthResult = {
  type: "success" | "failed";
  key?: string;
  access?: string;
  refresh?: string;
  expires?: number;
  error?: string;
  [k: string]: unknown;
};

export type OpenCodePromptOption = {
  label?: string;
  labels?: Record<string, string>;
  value: string;
  hint?: string;
  hints?: Record<string, string>;
};

export type OpenCodePrompt = {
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

export type OpenCodeAuthMethod = {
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

export type OpenCodeAuthHook = {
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
    provider?: Record<string, unknown>,
  ) => Promise<Record<string, unknown> | undefined>;
  checkin?: (
    getAuth: () => Promise<Record<string, unknown> | undefined>,
    provider?: Record<string, unknown>,
  ) => Promise<unknown>;
  methods?: OpenCodeAuthMethod[];
  import?: (texts: string[], opts?: { signal?: AbortSignal }) => Promise<unknown>;
};

export type OpenCodeHooks = {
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
  auth?: OpenCodeAuthHook;
};

export function sanitizeId(raw: string, fallback: string): string {
  const cleaned = raw
    .toLowerCase()
    .replace(/[^a-z0-9._-]+/g, "-")
    .replace(/^[._-]+|[._-]+$/g, "")
    .replace(/[._-]{2,}/g, "-");
  return /^[a-z0-9]+(?:[._-][a-z0-9]+)*$/.test(cleaned) ? cleaned : fallback;
}

export function asRecord(value: unknown): Record<string, unknown> | null {
  return value !== null && typeof value === "object" && !Array.isArray(value)
    ? value as Record<string, unknown>
    : null;
}

export function asJson(value: unknown): JsonValue {
  return JSON.parse(JSON.stringify(value ?? null)) as JsonValue;
}

export function localized(
  en?: string,
  map?: Record<string, string>,
  fallback = "",
): LocalizedText {
  const zh = map?.zh ?? map?.["zh-CN"];
  const enText = en ?? map?.en ?? map?.["en-US"] ?? fallback;
  if (zh) return { "zh-CN": zh, "en-US": enText || zh };
  return enText || fallback;
}

export function finiteNumber(value: unknown): number | undefined {
  return typeof value === "number" && Number.isFinite(value) ? value : undefined;
}

export function formatCompactNumber(value: number): string {
  const rounded = Math.round(value * 100) / 100;
  return rounded.toLocaleString("en-US", { maximumFractionDigits: 2 });
}

export function authToDraft(providerId: string, raw: Record<string, unknown>): ResourceDraft {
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
    (typeof cleaned.access === "string" && cleaned.access.trim()
      ? `oauth-${cleaned.access.slice(-8)}`
      : "") ||
    `${providerId}-${crypto.randomUUID().slice(0, 8)}`;
  return {
    key: candidateKey,
    privateData: asJson(cleaned),
    state: { status: "ready" },
  };
}

export function readPackageMetadata(dataDir: string): {
  options: Record<string, unknown>;
  maxConcurrency?: number;
} {
  try {
    const raw = Deno.readTextFileSync(`${dataDir}/package.json`);
    const pkg = asRecord(JSON.parse(raw));
    const magpie = asRecord(pkg?.magpie);
    const rawConcurrency = magpie?.maxConcurrency ?? pkg?.maxConcurrency;
    const maxConcurrency =
      typeof rawConcurrency === "number" && Number.isInteger(rawConcurrency) && rawConcurrency > 0
        ? rawConcurrency
        : undefined;
    return {
      options: asRecord(magpie?.options) ?? {},
      maxConcurrency,
    };
  } catch {
    return { options: {} };
  }
}

export function createShellShim(cwd: string) {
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
