import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { PluginResourceAction, PluginResourceView } from "../../src/api/generated";
import { AccountCard } from "../../src/features/providers/accounts/AccountCard";

const checkinAction: PluginResourceAction = {
  id: "checkin",
  displayName: { "zh-CN": "立即签到", "en-US": "Check in" },
  description: null,
  target: "resource",
  destructive: false,
};

const sampleAccount: PluginResourceView = {
  id: "res-1",
  state: { status: "ready", retryAtMs: null, message: null },
  displayName: "alice@example.com",
  description: "Free plan",
  preferred: false,
  maxConcurrency: null,
  inFlight: 0,
  usageFetchedAtMs: Date.now(),
  createdAtMs: 1_700_000_000_000,
  metrics: [
    {
      id: "balance",
      label: { "zh-CN": "余额", "en-US": "Balance" },
      unit: "text",
      value: 0,
      display: "7,799.95 积分",
    },
    {
      id: "window-0",
      label: "积分",
      unit: "percent",
      value: 75,
      amount: 750,
      limit: 1000,
      unitLabel: "积分",
      resetAtMs: Date.now() + 3 * 86_400_000,
    },
    {
      id: "window-1",
      label: "邀请",
      unit: "text",
      value: 0,
      display: "我的邀请码 ABC123",
      aside: true,
    },
  ],
};

describe("AccountCard", () => {
  it("renders plan badge, concurrency badge, quota bars, text metrics, and handles actions", () => {
    const onAction = vi.fn();
    const onRefresh = vi.fn();
    const onUpdateSettings = vi.fn();
    const onDelete = vi.fn();

    render(
      <AccountCard
        item={sampleAccount}
        locale="zh-CN"
        defaultMaxConcurrency={4}
        accountDisplayMode="full"
        actions={[checkinAction]}
        canRefresh
        disabled={false}
        refreshing={false}
        runningActionId={null}
        onAction={onAction}
        onRefresh={onRefresh}
        onUpdateSettings={onUpdateSettings}
        onOpenCustomConcurrency={vi.fn()}
        onDelete={onDelete}
      />,
    );

    expect(screen.getByText("alice@example.com")).toBeInTheDocument();
    expect(screen.getByText("Free plan")).toBeInTheDocument();
    expect(screen.getByText("并发 4")).toBeInTheDocument();
    expect(screen.getByText("7,799.95 积分")).toBeInTheDocument();
    expect(screen.getByRole("progressbar", { name: "积分" })).toHaveAttribute("aria-valuenow", "75");
    expect(screen.getByText("750 / 1,000 积分 · 剩余 75%")).toBeInTheDocument();
    expect(screen.getByText("我的邀请码 ABC123")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "设为首选" }));
    expect(onUpdateSettings).toHaveBeenCalledWith({ preferred: true });

    fireEvent.click(screen.getByRole("button", { name: "立即签到" }));
    expect(onAction).toHaveBeenCalledWith(checkinAction);

    fireEvent.click(screen.getByRole("button", { name: "刷新" }));
    expect(onRefresh).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByRole("button", { name: "删除" }));
    expect(onDelete).toHaveBeenCalledTimes(1);
  });

  it("masks display name in partial mode and shows preferred state", () => {
    render(
      <AccountCard
        item={{ ...sampleAccount, preferred: true, maxConcurrency: 0 }}
        locale="zh-CN"
        defaultMaxConcurrency={4}
        accountDisplayMode="partial"
        actions={[]}
        canRefresh={false}
        disabled={false}
        refreshing={false}
        runningActionId={null}
        onAction={vi.fn()}
        onRefresh={vi.fn()}
        onUpdateSettings={vi.fn()}
        onOpenCustomConcurrency={vi.fn()}
        onDelete={vi.fn()}
      />,
    );

    expect(screen.queryByText("alice@example.com")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "首选" })).toBeInTheDocument();
    expect(screen.getByText("并发 不限制")).toBeInTheDocument();
  });
});
