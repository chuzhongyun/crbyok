/**
 * Groups upstream model IDs by recognizable model family / vendor prefix so
 * large provider catalogs (like relays / aggregators) scan cleanly.
 */
const FAMILY_RULES: ReadonlyArray<{ pattern: RegExp; label: () => string }> = [
  { pattern: /(^|[/:_-])deepseek/i, label: () => "DeepSeek" },
  { pattern: /(^|[/:_-])(claude|anthropic)/i, label: () => "Anthropic" },
  { pattern: /(^|[/:_-])(gpt|o[134]($|[-_.:])|chatgpt|openai)/i, label: () => "OpenAI" },
  { pattern: /(^|[/:_-])(glm|zhipu|chatglm)/i, label: () => t("智谱") },
  { pattern: /(^|[/:_-])(kimi|moonshot|^k[23]($|[-_.]))/i, label: () => t("月之暗面") },
  { pattern: /(^|[/:_-])minimax/i, label: () => "MiniMax" },
  { pattern: /(^|[/:_-])(qwen|qwq|wanx|tongyi)/i, label: () => t("通义千问") },
  { pattern: /(^|[/:_-])(gemini|gemma|google)/i, label: () => "Google" },
  { pattern: /(^|[/:_-])(grok|xai)/i, label: () => "xAI" },
  { pattern: /(^|[/:_-])(llama|meta)/i, label: () => "Meta" },
  { pattern: /(^|[/:_-])(mistral|mixtral|codestral|pixtral)/i, label: () => "Mistral" },
  { pattern: /(^|[/:_-])(doubao|ark|seed)/i, label: () => t("字节跳动") },
  { pattern: /(^|[/:_-])(step|stepfun)/i, label: () => t("阶跃星辰") },
  { pattern: /(^|[/:_-])(mimo|xiaomi)/i, label: () => t("小米") },
];

export function modelFamilyLabel(modelId: string): string {
  const value = modelId.trim();
  for (const rule of FAMILY_RULES) {
    if (rule.pattern.test(value)) return rule.label();
  }
  const slash = value.indexOf("/");
  if (slash > 0) {
    return value.slice(0, slash);
  }
  return t("其他");
}

export type ModelFamilyGroup<T> = {
  family: string;
  items: T[];
};

export function groupByModelFamily<T>(
  items: T[],
  getModelId: (item: T) => string,
): ModelFamilyGroup<T>[] {
  const groups = new Map<string, T[]>();
  for (const item of items) {
    const family = modelFamilyLabel(getModelId(item));
    const bucket = groups.get(family);
    if (bucket) bucket.push(item);
    else groups.set(family, [item]);
  }
  const other = t("其他");
  return [...groups.entries()]
    .sort(([left], [right]) => {
      if (left === other && right !== other) return 1;
      if (right === other && left !== other) return -1;
      return 0;
    })
    .map(([family, grouped]) => ({ family, items: grouped }));
}

export function formatContextShort(tokens: number | null | undefined): string | null {
  if (!tokens || tokens <= 0) return null;
  if (tokens >= 1_000_000) {
    const m = tokens / 1_000_000;
    return Number.isInteger(m) ? `${m}M` : `${m.toFixed(1)}M`;
  }
  if (tokens >= 1_000) {
    return `${Math.round(tokens / 1_000)}K`;
  }
  return String(tokens);
}
