import { render, screen, within } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { HomeMetrics } from "../../src/features/usage/metrics/HomeMetrics";

vi.mock("../../src/ui/Tooltip", () => ({
  useTooltip: () => ({
    show: vi.fn(),
    hide: vi.fn(),
  }),
}));

const SAMPLE_METRICS = {
  llmCalls: 10,
  successfulCalls: 9,
  failedCalls: 1,
  tokenUsage: 2_000_000,
  promptTokens: 1_500_000,
  cacheReadTokens: 1_000_000,
  cacheWriteTokens: 0,
};

it("shows call counts, token usage and cache hits from the overview alone", () => {
  render(<HomeMetrics data={SAMPLE_METRICS} />);

  const stats = within(screen.getByRole("region", { name: "调用统计" }));
  expect(stats.getAllByRole("article")).toHaveLength(4);
  for (const label of ["LLM 调用", "未成功", "Token 消耗", "缓存命中率"]) {
    expect(stats.getByText(label)).toBeInTheDocument();
  }
  expect(stats.getByText("占比 10.00%")).toBeInTheDocument();
  expect(stats.getByText("66.7%")).toBeInTheDocument();
});
