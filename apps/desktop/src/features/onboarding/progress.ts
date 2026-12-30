import type { HarnessClient, ModelType } from "../../api/generated";
import { readLocal, writeLocal } from "../../app/experience";
export type Setup = {
  clients: HarnessClient[];
  mode: "smart" | "step" | "quick";
  step: number;
  detail: boolean;
  source: "existing" | "key" | "plugin";
  name: string;
  url: string;
  protocol: ModelType;
  chosen: string[];
  selected: string[];
  discovered: string[];
  completed: Partial<Record<HarnessClient, number>>;
};
export const initialSetup: Setup = {
  clients: [],
  mode: "smart",
  step: 0,
  detail: false,
  source: "existing",
  name: "",
  url: "",
  protocol: "openai",
  chosen: [],
  selected: [],
  discovered: [],
  completed: {},
};
export const resumeSetup = () => readLocal<Setup | null>("setup", null);
export function rememberSetup(d: Setup | null) {
  // Never persist authorization headers, URL parameters, passwords or pending API keys.
  if (!d) return writeLocal("setup", null);
  let url = "";
  try {
    const u = new URL(d.url);
    if (["http:", "https:"].includes(u.protocol)) url = u.origin;
  } catch {
    /* incomplete address */
  }
  return writeLocal("setup", { ...d, url });
}
export const isSkipped = () => readLocal("skip-welcome", false);
export function skip() {
  writeLocal("skip-welcome", true);
  rememberSetup(null);
}
export function recommendations(names: string[], pref: string) {
  const seen = new Set<string>(),
    result: string[] = [];
  const priority =
    pref === "speed"
      ? /flash|mini|quick|lite/i
      : pref === "quality"
        ? /pro|opus|large|ultra/i
        : pref === "cost"
          ? /nano|mini|lite|small/i
          : /sonnet|gpt-|deepseek|gemini|qwen|claude/i;
  for (const n of names) {
    if (!priority.test(n) || /embed|image|voice|audio|tts|moderation|video|rerank/i.test(n)) continue;
    const series = n.toLowerCase().split(/[-/.]/)[0];
    if (seen.has(series)) continue;
    seen.add(series);
    result.push(n);
    if (result.length === 4) break;
  }
  return result;
}
