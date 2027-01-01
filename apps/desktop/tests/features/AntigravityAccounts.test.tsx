import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";
import { AntigravityAccounts } from "../../src/features/providers/agents/AntigravityAccounts";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, Channel: class {}, invoke }));
vi.mock("../../src/ui/VirtualList", () => ({
  VirtualList: ({ items, children }: { items: { id: string | null }[]; children: (item: unknown) => ReactNode }) =>
    <div>{items.map(item => <div key={item.id ?? "default"}>{children(item)}</div>)}</div>,
}));

describe("Antigravity profiles", () => {
  it("saves a verified login separately, then rechecks status only on manual selection", async () => {
    const saved = { id: "work", label: "Work" };
    const accounts = { profiles: [] as (typeof saved)[], selected: null as string | null, machineLabel: null };
    invoke.mockImplementation(async (method, { operation }) => {
      if (method === "agent_status") return "authorized";
      if (operation.type === "add") accounts.profiles = [saved];
      if (operation.type === "select") accounts.selected = operation.id;
      return { ...accounts };
    });
    render(<AntigravityAccounts enabled cursorAcp delegation={false} busy={false} onDelegate={vi.fn()} onCursorAcp={vi.fn()} />);
    fireEvent.click(await screen.findByRole("button", { name: "添加账号" }));
    fireEvent.change(screen.getByLabelText("账号名称"), { target: { value: "Work" } });
    fireEvent.click(screen.getByRole("button", { name: "登录 Google" }));
    await screen.findByText("Work");
    expect(accounts.selected).toBeNull();
    expect(invoke).toHaveBeenCalledWith("antigravity_accounts", { operation: { type: "add", label: "Work" } });
    fireEvent.click(screen.getByRole("button", { name: "切换到此账号" }));
    await waitFor(() => expect(invoke.mock.calls.filter(([cmd]) => cmd === "agent_status")).toHaveLength(2));
    expect(accounts.selected).toBe("work");
    expect(screen.queryByRole("button", { name: "移除" })).toBeNull();
    expect(invoke.mock.calls.some(([cmd]) => cmd === "agent_connect")).toBe(false);
  });
});
