import { useSyncExternalStore } from "react";

export const destinations = [
  "/calls",
  "/usage",
  "/providers",
  "/models",
  "/routing-groups",
  "/plugins",
  "/remote",
  "/api-service",
  "/history",
  "/trash",
];
export const pages = ["clients", "metrics", "recent"];
export const metrics = ["messages", "calls", "tokens", "cache"];
export const defaults = {
  side: "auto",
  panel: "float",
  start: "auto",
  layout: "auto",
  calls: "request",
  order: destinations,
  hidden: [] as string[],
  home: pages,
  metric: metrics,
  muted: [] as string[],
  prompt: 3,
  discover: "notice",
  returning: "auto",
  keepLog: 90,
  keepTrash: 30,
  keepUndo: 30,
  maxMB: 32,
  cleanup: "oldest",
};
const scope = (window as Window & { __previewScope?: string }).__previewScope ?? ("__TAURI_INTERNALS__" in window ? crypto.randomUUID() : "web");
export const localKey = (id: string) => "crbyok:" + scope + ":" + id;
export function readLocal<T>(id: string, initial: T): T {
  try {
    return JSON.parse(localStorage.getItem(localKey(id)) ?? "null") ?? initial;
  } catch {
    return initial;
  }
}
export function writeLocal(id: string, value: unknown) {
  try {
    localStorage.setItem(localKey(id), JSON.stringify(value));
    return true;
  } catch {
    return false;
  }
}
let state = { ...defaults, ...readLocal<Partial<typeof defaults>>("desktop", {}) };
const listeners = new Set<() => void>();
export function configure(diff: Partial<typeof defaults>) {
  state = { ...state, ...diff };
  writeLocal("desktop", state);
  listeners.forEach((fn) => fn());
}
export const experience = () => state;
function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}
export const useExperience = () => useSyncExternalStore(subscribe, experience);
export function toggle<T>(list: T[], value: T) {
  return list.includes(value) ? list.filter((v) => v !== value) : [...list, value];
}
export function move(list: string[], i: number, offset: number) {
  const result = [...list];
  result.splice(i + offset, 0, ...result.splice(i, 1));
  return result;
}
export function startupPath(last?: string) {
  const mode = state.start;
  if (mode === "last") return last;
  if (mode === "auto") return undefined;
  return [
    "/",
    "/settings",
    ...destinations,
    "/harness/cursor",
    "/harness/codex",
    "/harness/claude-code",
    "/harness/claude-desktop",
  ].includes(mode)
    ? mode
    : undefined;
}
