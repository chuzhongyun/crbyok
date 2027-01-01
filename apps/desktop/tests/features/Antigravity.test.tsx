import { act, fireEvent, render, renderHook, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { AgentPanel } from "../../src/features/providers/agents/AgentPanel";
import { useAgent } from "../../src/features/providers/agents/useAgent";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn().mockResolvedValue(undefined) }));
vi.mock("@tauri-apps/api/core", () => ({
  isTauri: () => true,
  Channel: class {},
  invoke,
}));

describe("Local agents", () => {
  beforeEach(() => {
    localStorage.clear();
    invoke.mockReset().mockImplementation(async (command: string) => command === "agent_status" ? "authorized" : undefined);
  });

  it("opens the official Codex process without asking Google to sign in", async () => {
    const onCursorAcp = vi.fn();
    invoke.mockResolvedValueOnce("missing");
    render(<AgentPanel kind="codex" enabled busy={false} delegation={false} onDelegate={vi.fn()} cursorAcp={false} onCursorAcp={onCursorAcp} />);
    fireEvent.click(screen.getByRole("switch", { name: "在 Cursor 模型列表中显示 Codex" }));
    expect(onCursorAcp).toHaveBeenCalledWith(true);
    fireEvent.click(await screen.findByRole("button", { name: "下载并打开 Codex" }));
    expect(invoke).toHaveBeenCalledWith("agent_status", { kind: "codex" });
    const [command, { kind, events }] = invoke.mock.calls[1];
    expect([command, kind]).toEqual(["agent_connect", "codex"]);
    act(() => events.onmessage({ type: "ready", levels: [], model: "a", models: [{ value: "a", label: "Model A" }] }));
    expect(screen.getByLabelText("发送给 Codex")).toBeInTheDocument();
    expect(screen.queryByText("退出登录")).toBeNull();
    expect(localStorage.getItem("crbyok.antigravity.previouslyAuthorized")).toBeNull();
  });

  const ready = { type: "ready", levels: [], effort: null, model: "gemini", models: [{ value: "gemini", label: "Gemini" }] };
  const enabledPanel = <AgentPanel enabled delegation={false} busy={false} onDelegate={vi.fn()} cursorAcp onCursorAcp={vi.fn()} />;

  it("only checks status on mount and starts download and login after a click", async () => {
    invoke.mockResolvedValueOnce("missing");
    const onDelegate = vi.fn();
    const onCursorAcp = vi.fn();
    const panel = render(<AgentPanel enabled delegation={false} busy={false} onDelegate={onDelegate} cursorAcp={false} onCursorAcp={onCursorAcp} />);
    fireEvent.click(screen.getByRole("switch", { name: "在 Cursor 模型列表中显示 Antigravity" }));
    expect(onCursorAcp).toHaveBeenCalledWith(true);
    expect(onDelegate).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("switch", { name: "允许 Cursor 委派给 Antigravity 子 Agent" }));
    expect(onDelegate).toHaveBeenCalledWith(true);
    expect(await screen.findByText("未安装 CLI")).toBeInTheDocument();
    expect(invoke).toHaveBeenCalledTimes(1);
    expect(invoke).toHaveBeenCalledWith("agent_status", { kind: "antigravity" });
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: "下载并登录" })); });
    const [method, { id, events }] = invoke.mock.calls[1];
    expect(method).toBe("agent_connect");
    act(() => events.onmessage({ type: "auth" }));
    expect(screen.getByText("请在系统浏览器中完成 Google 登录。")).toBeInTheDocument();
    expect(invoke).toHaveBeenCalledWith("agent_action", { kind: "antigravity", id, action: { type: "login" } });
    panel.rerender(<AgentPanel enabled={false} delegation busy={false} onDelegate={onDelegate} cursorAcp={false} onCursorAcp={onCursorAcp} />);
    expect(invoke).toHaveBeenLastCalledWith("agent_action", { kind: "antigravity", id, action: { type: "disconnect" } });
    expect(screen.queryByRole("button")).toBeNull();
  });

  it("returns to an authorized idle state after login, without starting a chat", async () => {
    invoke.mockResolvedValueOnce("signedOut");
    render(enabledPanel);
    fireEvent.click(await screen.findByRole("button", { name: "登录 Google" }));
    const { id, events } = invoke.mock.calls[1][1];
    act(() => events.onmessage({ type: "auth" }));
    expect(invoke).toHaveBeenCalledWith("agent_action", { kind: "antigravity", id, action: { type: "login" } });
    act(() => events.onmessage(ready));
    expect(screen.getByText("Google 已登录")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "打开独立对话" })).toBeInTheDocument();
    expect(screen.queryByLabelText("发送给 Antigravity")).toBeNull();
    expect(invoke).toHaveBeenCalledWith("agent_action", { kind: "antigravity", id, action: { type: "disconnect" } });
  });

  it("rechecks a returning user, distinguishes expiration and never signs in automatically", async () => {
    const panel = render(enabledPanel);
    expect(await screen.findByText("Google 已登录")).toBeInTheDocument();
    expect(screen.getByText(/Cursor 可直接使用/)).toBeInTheDocument();
    panel.unmount();
    invoke.mockResolvedValueOnce("signedOut");
    render(enabledPanel);
    expect(await screen.findByText("Google 授权已失效")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "重新登录" })).toBeInTheDocument();
    expect(invoke.mock.calls.map(([name]) => name)).toEqual(["agent_status", "agent_status"]);
  });

  it("keeps authorization when a chat ends and clears it on explicit logout", async () => {
    render(enabledPanel);
    fireEvent.click(await screen.findByRole("button", { name: "打开独立对话" }));
    const { events } = invoke.mock.calls[1][1];
    act(() => events.onmessage(ready));
    fireEvent.click(screen.getByRole("button", { name: "结束会话" }));
    expect(screen.getByText("Google 已登录")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "退出登录" }));
    const logout = invoke.mock.calls.at(-1)![1];
    act(() => logout.events.onmessage(ready));
    expect(invoke).toHaveBeenCalledWith("agent_action", { kind: "antigravity", id: logout.id, action: { type: "logout" } });
    act(() => logout.events.onmessage({ type: "signedOut" }));
    expect(screen.getByRole("button", { name: "登录 Google" })).toBeInTheDocument();
    invoke.mockResolvedValueOnce("signedOut");
    await act(async () => { window.dispatchEvent(new Event("focus")); });
    expect(screen.getByText("Google 未登录")).toBeInTheDocument();
  });

  it("offers a retry after a timeout instead of assuming the authorization expired", async () => {
    invoke.mockRejectedValueOnce("timeout");
    render(enabledPanel);
    fireEvent.click(await screen.findByRole("button", { name: "重新检查" }));
    expect(await screen.findByText("Google 已登录")).toBeInTheDocument();
    expect(invoke).toHaveBeenCalledTimes(2);
  });

  it("uses the current model's effort and clears it on a model without levels", async () => {
    render(enabledPanel);
    fireEvent.click(await screen.findByRole("button", { name: "打开独立对话" }));
    const [, { id, events }] = invoke.mock.calls[1];
    const models = [{ value: "a", label: "A" }, { value: "b", label: "B" }];
    const levels = [{ value: "medium", label: "Medium" }, { value: "high", label: "High" }];
    act(() => events.onmessage({ type: "ready", models, model: "a", levels, effort: "medium" }));
    expect(screen.getByLabelText("推理强度")).toHaveTextContent("Medium");
    const effort = screen.getByLabelText("推理强度");
    fireEvent.keyDown(effort, { key: "ArrowDown" });
    fireEvent.keyDown(effort, { key: "Enter" });
    expect(effort).toHaveTextContent("High");
    fireEvent.change(screen.getByLabelText("发送给 Antigravity"), { target: { value: "Question" } });
    fireEvent.click(screen.getByRole("button", { name: "发送" }));
    expect(invoke).toHaveBeenCalledWith("agent_action", { kind: "antigravity", id, action: { type: "prompt", text: "Question", model: "a", effort: "high" } });
    act(() => events.onmessage({ type: "ready", models, model: "a", levels, effort: "high" }));
    const model = screen.getByLabelText("模型");
    fireEvent.keyDown(model, { key: "ArrowDown" });
    fireEvent.keyDown(model, { key: "Enter" });
    expect(invoke).toHaveBeenLastCalledWith("agent_action", { kind: "antigravity", id, action: { type: "model", model: "b" } });
    expect(screen.getByLabelText("推理强度")).toBeDisabled();
    act(() => events.onmessage({ type: "ready", models, model: "b", levels: [], effort: null }));
    expect(screen.queryByLabelText("推理强度")).toBeNull();
    fireEvent.change(screen.getByLabelText("发送给 Antigravity"), { target: { value: "Next" } });
    fireEvent.click(screen.getByRole("button", { name: "发送" }));
    expect(invoke).toHaveBeenLastCalledWith("agent_action", { kind: "antigravity", id, action: { type: "prompt", text: "Next", model: "b", effort: undefined } });
  });

  it("sends only the new prompt and ignores late messages from disconnected sessions", async () => {
    invoke.mockClear();
    const { result } = renderHook(() => useAgent());
    await act(async () => result.current.connect());
    const { events, id } = invoke.mock.calls[1][1];
    act(() => events.onmessage(ready));
    const action = { type: "prompt" as const, model: result.current.model, text: "hello" };
    act(() => result.current.action(action));
    expect(invoke).toHaveBeenLastCalledWith("agent_action", { kind: "antigravity", id, action });
    act(() => {
      events.onmessage({ type: "chunk", text: "one" });
      events.onmessage({ type: "chunk", text: " two" });
      events.onmessage({ type: "done", reason: "end_turn" });
      events.onmessage(ready);
    });
    expect(result.current.turns).toEqual([{ question: "hello", answer: "one two", reason: "end_turn" }]);
    act(() => result.current.action({ type: "disconnect" }));
    act(() => events.onmessage(ready));
    expect(result.current.turns).toEqual([]);
    expect(result.current.status).toBe("idle");
  });
});
