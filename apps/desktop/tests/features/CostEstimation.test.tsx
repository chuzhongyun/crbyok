import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { TokenPricingSettings } from "../../src/api/generated";
import { HomeMetrics } from "../../src/features/home/metrics/HomeMetrics";
import { PricingSettingsCard } from "../../src/features/settings/PricingSettingsCard";
import { ValueEstimationSettingsRow } from "../../src/features/settings/ValueEstimationSettingsRow";

const { mutateAsyncMock, usePricingMock } = vi.hoisted(() => ({
  mutateAsyncMock: vi.fn(),
  usePricingMock: vi.fn(),
}));

vi.mock("../../src/api/settings", () => ({
  DEFAULT_TOKEN_PRICING: {
    enabled: false,
    input_per_million: 5.0,
    output_per_million: 25.0,
    cache_read_per_million: 0.5,
    cache_write_per_million: 6.25,
  },
  usePricing: usePricingMock,
  useSetPricing: () => ({
    mutateAsync: mutateAsyncMock,
  }),
}));

vi.mock("../../src/ui/Tooltip", () => ({
  useTooltip: () => ({
    show: vi.fn(),
    hide: vi.fn(),
  }),
}));

vi.mock("../../src/ui/message", () => ({
  useMessage: () => vi.fn(),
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

function pricing(overrides: Partial<TokenPricingSettings> = {}): TokenPricingSettings {
  return {
    enabled: false,
    input_per_million: 5.0,
    output_per_million: 25.0,
    cache_read_per_million: 0.5,
    cache_write_per_million: 6.25,
    ...overrides,
  };
}

describe("cost estimation toggle", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("hides the cost estimation tile on overview when disabled by default", () => {
    usePricingMock.mockReturnValue({ data: pricing({ enabled: false }) });

    render(<HomeMetrics data={SAMPLE_METRICS} />);

    expect(screen.getByText("缓存命中率")).toBeInTheDocument();
    expect(screen.getByText("LLM 调用")).toBeInTheDocument();
    expect(screen.getByText("Token 消耗")).toBeInTheDocument();
    expect(screen.queryByText("价值估算")).not.toBeInTheDocument();
  });

  it("shows the cost estimation tile on overview when enabled", () => {
    usePricingMock.mockReturnValue({ data: pricing({ enabled: true }) });

    render(<HomeMetrics data={SAMPLE_METRICS} />);

    expect(screen.getByText("价值估算")).toBeInTheDocument();
    // 0.5M input * $5 + 0.5M output * $25 + 1.0M cacheRead * $0.5 = $15.50
    expect(screen.getByText("$15.50")).toBeInTheDocument();
  });

  it("hides PricingSettingsCard when disabled and persists toggle changes in ValueEstimationSettingsRow", async () => {
    usePricingMock.mockReturnValue({ data: pricing({ enabled: false }) });
    mutateAsyncMock.mockResolvedValue(pricing({ enabled: true }));

    render(
      <>
        <ValueEstimationSettingsRow />
        <PricingSettingsCard />
      </>,
    );

    const toggle = screen.getByRole("switch", { name: "启用价值估算" });
    expect(toggle).toHaveAttribute("aria-checked", "false");
    expect(screen.queryByText("编辑")).not.toBeInTheDocument();
    expect(screen.queryByText("输入价格（$/1M）")).not.toBeInTheDocument();

    fireEvent.click(toggle);

    await waitFor(() => {
      expect(mutateAsyncMock).toHaveBeenCalledWith(pricing({ enabled: true }));
    });
  });

  it("shows pricing fields and edit button when enabled", () => {
    usePricingMock.mockReturnValue({ data: pricing({ enabled: true }) });

    render(
      <>
        <ValueEstimationSettingsRow />
        <PricingSettingsCard />
      </>,
    );

    expect(screen.getByRole("switch", { name: "启用价值估算" })).toHaveAttribute("aria-checked", "true");
    expect(screen.getByText("编辑")).toBeInTheDocument();
    expect(screen.getByText("输入价格（$/1M）")).toBeInTheDocument();
  });
});
