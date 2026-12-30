import type { ProviderFormInput } from "../../api/providers";

type Connection = Pick<ProviderFormInput, "name" | "type" | "base_url" | "openai_endpoint">;

export const providerPresets: Connection[] = [
  { name: "OpenAI", type: "openai", base_url: "https://api.openai.com", openai_endpoint: "/v1/responses" },
  { name: "Anthropic", type: "anthropic", base_url: "https://api.anthropic.com", openai_endpoint: "" },
  { name: "Gemini", type: "gemini", base_url: "https://generativelanguage.googleapis.com", openai_endpoint: "" },
  { name: "DeepSeek", type: "openai", base_url: "https://api.deepseek.com", openai_endpoint: "/v1/chat/completions" },
  { name: "OpenRouter", type: "openai", base_url: "https://openrouter.ai/api", openai_endpoint: "/v1/chat/completions" },
  { name: "Ollama", type: "openai", base_url: "http://127.0.0.1:11434", openai_endpoint: "/v1/chat/completions" },
];

export function originOf(value: string) {
  try { return new URL(value).origin; } catch { return ""; }
}

export function localChat(form: Pick<ProviderFormInput, "type" | "openai_endpoint" | "base_url">) {
  return form.type === "openai" && form.openai_endpoint === "/v1/chat/completions"
    && ["http://127.0.0.1:11434", "http://localhost:11434"].includes(originOf(form.base_url));
}

export function requestPreview(form: ProviderFormInput) {
  if (!originOf(form.base_url)) return "";
  const url = new URL(form.base_url);
  const base = url.pathname.replace(/\/+$/, "");
  const versioned = /\/v\d+(alpha|beta)?$/i.test(base);
  if (!form.use_full_url) {
    if (form.type === "gemini") {
      if (!/:(streamG|g)enerateContent/.test(base)) {
        url.pathname = base + (versioned ? "" : "/v1beta") + "/models/{model}:streamGenerateContent";
      }
    } else {
      const path = form.type === "anthropic" ? "/v1/messages" : form.openai_endpoint || "/v1/responses";
      url.pathname = base + (versioned ? path.replace(/^\/v1/, "") : path);
    }
  }
  return url.origin + url.pathname.replace("%7Bmodel%7D", "{model}");
}
