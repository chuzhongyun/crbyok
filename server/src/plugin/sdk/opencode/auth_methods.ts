import type { PluginContext } from "../plugin.ts";
import type {
  FormAddField,
  FormAddMethod,
  OAuth2AddMethod,
  ResourceDraft,
  ResourceImportFile,
  ResourceImportSupport,
} from "../resource.ts";
import {
  asRecord,
  authToDraft,
  localized,
  type OpenCodeAuthHook,
  type OpenCodeAuthMethod,
  type OpenCodeAuthResult,
  type OpenCodePrompt,
  sanitizeId,
} from "./types.ts";

type PendingOAuth = {
  status: "pending" | "completed" | "failed";
  resources?: ResourceDraft[];
  message?: string;
  inputMode?: "code";
  callbackFn?: (code?: string) => Promise<OpenCodeAuthResult>;
};

const pendingOAuth = new Map<string, PendingOAuth>();

function extractUserCode(instructions?: string): string {
  if (!instructions) return "";
  const match = instructions.match(/\b([A-Z0-9]{4,5}-[A-Z0-9]{4,5})\b/) ??
    instructions.match(/code[:\s]+([A-Z0-9-]{4,16})/i);
  return match ? match[1] : "";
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

export function buildApiFormMethod(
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

export function buildOAuthMethod(
  providerId: string,
  method: OpenCodeAuthMethod,
  index: number,
): OAuth2AddMethod {
  const methodId = sanitizeId(`oauth-${index + 1}`, `oauth-${index + 1}`);
  const prompts = Array.isArray(method.prompts) ? method.prompts : [];
  const fields: FormAddField[] = prompts.map((prompt) => {
    const field = promptToFormField(prompt);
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

export function buildImportSupport(
  providerId: string,
  authHook: OpenCodeAuthHook,
): ResourceImportSupport {
  return {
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
    async parse(files: ResourceImportFile[], context: PluginContext) {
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
            } else if (
              typeof obj.key === "string" || typeof obj.access === "string" ||
              typeof obj.token === "string"
            ) {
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
  };
}
