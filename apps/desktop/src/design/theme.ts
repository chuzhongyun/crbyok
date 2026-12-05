export const themeIds = ["system", "default-dark", "default-light"] as const;
export type ThemeId = (typeof themeIds)[number];
export type ResolvedThemeId = "default-dark" | "default-light";

export const themeOptions = [
  { id: "system" },
  { id: "default-dark" },
  { id: "default-light" },
] satisfies { id: ThemeId }[];

const LIGHT_MEDIA_QUERY = "(prefers-color-scheme: light)";

export function isThemeId(value: string | null): value is ThemeId {
  return value !== null && themeIds.some((id) => id === value);
}

export function resolveTheme(themeId: ThemeId): ResolvedThemeId {
  if (themeId !== "system") return themeId;
  if (typeof window !== "undefined" && typeof window.matchMedia === "function") {
    return window.matchMedia(LIGHT_MEDIA_QUERY).matches ? "default-light" : "default-dark";
  }
  return "default-dark";
}

export function applyTheme(themeId: ThemeId): ResolvedThemeId {
  const resolved = resolveTheme(themeId);
  const light = resolved === "default-light";
  const background = light ? "#fcfcfc" : "#141414";
  document.documentElement.dataset.theme = resolved;
  document.documentElement.style.setProperty("--startup-background", background);
  document.documentElement.style.colorScheme = light ? "light" : "dark";
  document.querySelector('meta[name="theme-color"]')?.setAttribute("content", background);
  return resolved;
}

export function watchSystemTheme(onChange: () => void): () => void {
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") {
    return () => {};
  }
  const media = window.matchMedia(LIGHT_MEDIA_QUERY);
  const listener = () => onChange();
  if (typeof media.addEventListener === "function") {
    media.addEventListener("change", listener);
    return () => media.removeEventListener("change", listener);
  }
  if (typeof media.addListener === "function") {
    media.addListener(listener);
    return () => media.removeListener(listener);
  }
  return () => {};
}
