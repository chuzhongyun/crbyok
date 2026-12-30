import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { DailyTokenUsageChart } from "../../src/features/usage/charts/DailyTokenUsageChart";

vi.mock("../../src/features/usage/charts/EChart", () => ({
  EChart: ({ className }: { className?: string }) => <div data-testid="mock-echart" className={className} />,
}));

describe("DailyTokenUsageChart", () => {
  it("toggles between the EChart canvas and an accessible data table", () => {
    render(
      <DailyTokenUsageChart
        granularity="day"
        data={[
          { bucketStartMs: Date.UTC(2026, 11, 1), inputTokens: 1200, outputTokens: 300, cacheReadTokens: 500, cacheWriteTokens: 100 },
          { bucketStartMs: Date.UTC(2026, 11, 2), inputTokens: 800, outputTokens: 200, cacheReadTokens: 400, cacheWriteTokens: 50 },
        ]}
      />,
    );

    expect(screen.getByTestId("mock-echart")).toBeInTheDocument();
    expect(screen.queryByRole("table")).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "查看数据表" }));
    expect(screen.getByRole("table")).toBeInTheDocument();
    expect(screen.getByText("1,200")).toBeInTheDocument();
    expect(screen.getByText("800")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "切换为图表" }));
    expect(screen.getByTestId("mock-echart")).toBeInTheDocument();
  });
});
