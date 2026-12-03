import type { EChartsCoreOption } from "echarts/core";
import type { CallSummary } from "../../../api/generated";
import { useChartTheme } from "./chartTheme";
import { EChart } from "./EChart";

export function LatencyChart({ calls }: { calls: CallSummary[] }) {
  const chartTheme = useChartTheme();
  const points = calls.slice(0, 20).reverse();
  const option: EChartsCoreOption = {
    animationDuration: 280,
    color: ["#d79a62", "#ad84cf", "#72a8d8"],
    grid: { top: 22, right: 18, bottom: 30, left: 48 },
    legend: { top: 0, right: 8, textStyle: { color: chartTheme.legend } },
    tooltip: { trigger: "axis" },
    xAxis: { type: "category", data: points.map((call) => new Date(call.created_at_ms).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })), axisLabel: { color: chartTheme.axis }, axisLine: { lineStyle: { color: chartTheme.axisLine } } },
    yAxis: { type: "value", axisLabel: { color: chartTheme.axis, formatter: "{value} ms" }, splitLine: { lineStyle: { color: chartTheme.grid } } },
    series: [
      { name: "TTFR", type: "line", smooth: true, symbol: "none", data: points.map((call) => call.ttfr_ms ?? 0) },
      { name: "TTFT", type: "line", smooth: true, symbol: "none", data: points.map((call) => call.ttft_ms ?? 0) },
      { name: t("总耗时"), type: "line", smooth: true, symbol: "none", data: points.map((call) => call.duration_ms ?? 0) },
    ],
  };
  return <EChart option={option} />;
}
