export type Locale = "zh-CN" | "en-US" | "pt-BR";
export type CommitPromptLocale = "zh-CN" | "en-US";

export function commitPromptLocale(locale: Locale): CommitPromptLocale {
  return locale === "zh-CN" ? "zh-CN" : "en-US";
}

export type TranslationValue = string | number;
export type TranslationParams = Readonly<Record<string, TranslationValue>>;

const localeCache = new Map<Locale, Record<string, string>>([["zh-CN", {}]]);
let sourceMessagesPromise: Promise<Record<string, string>> | null = null;
let currentMessages: Record<string, string> = {};

function loadSourceMessages(): Promise<Record<string, string>> {
  if (!sourceMessagesPromise) {
    sourceMessagesPromise = import("./locales/zh-CN.json").then((mod) => mod.default as Record<string, string>);
  }
  return sourceMessagesPromise;
}

async function loadTargetCatalog(locale: Exclude<Locale, "zh-CN">): Promise<Record<string, string>> {
  if (locale === "en-US") {
    return (await import("./locales/en-US.json")).default as Record<string, string>;
  }
  return (await import("./locales/pt-BR.json")).default as Record<string, string>;
}

export async function loadRuntimeLocale(locale: Locale): Promise<void> {
  const cached = localeCache.get(locale);
  if (cached) {
    currentMessages = cached;
    return;
  }
  if (locale === "zh-CN") {
    currentMessages = {};
    return;
  }
  const [sourceMessages, target] = await Promise.all([
    loadSourceMessages(),
    loadTargetCatalog(locale),
  ]);
  const built: Record<string, string> = {};
  for (const [id, source] of Object.entries(sourceMessages)) {
    built[source] = target[id] || source;
  }
  localeCache.set(locale, built);
  currentMessages = built;
}

export function t(source: string, params?: TranslationParams): string {
  const translated = currentMessages[source] || source;
  if (!params) return translated;
  return translated.replace(/\{([A-Za-z_][A-Za-z0-9_]*)\}/g, (_match, name: string) => {
    if (!Object.prototype.hasOwnProperty.call(params, name)) {
      throw new Error(`Missing i18n parameter: ${name}`);
    }
    return String(params[name]);
  });
}
