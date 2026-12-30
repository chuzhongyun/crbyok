import { resolveTheme, watchSystemTheme } from "../../../design/theme";
import { useMemo, useSyncExternalStore } from "react";
import { usePreferences } from "../../../app/preferences";

export type ChartChromeColors = {
  axis: string;
  legend: string;
  grid: string;
  axisLine: string;
};

const FALLBACKS: Record<"default-dark" | "default-light", ChartChromeColors> = {
  "default-dark": {
    axis: "#9a9a9a",
    legend: "#b0b0b0",
    grid: "rgba(255, 255, 255, 0.1)",
    axisLine: "rgba(255, 255, 255, 0.18)",
  },
  "default-light": {
    axis: "#666666",
    legend: "#555555",
    grid: "rgba(0, 0, 0, 0.08)",
    axisLine: "rgba(0, 0, 0, 0.16)",
  },
};

function readCssToken(name: string, fallback: string): string {
  if (typeof window === "undefined" || typeof document === "undefined") return fallback;
  const value = getComputedStyle(document.documentElement).getPropertyValue(name).trim();
  return value || fallback;
}

export function useChartTheme(): ChartChromeColors {
  const { theme } = usePreferences();
  const resolved = useSyncExternalStore(watchSystemTheme, () => resolveTheme(theme));
  return useMemo(() => {
    const fallback = FALLBACKS[resolved];
    return {
      axis: readCssToken("--oa-chart-axis", fallback.axis),
      legend: readCssToken("--oa-chart-legend", fallback.legend),
      grid: readCssToken("--oa-chart-grid", fallback.grid),
      axisLine: readCssToken("--oa-chart-axis-line", fallback.axisLine),
    };
  }, [resolved]);
}
