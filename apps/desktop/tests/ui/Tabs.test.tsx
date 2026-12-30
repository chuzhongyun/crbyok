import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import { Tabs } from "../../src/ui/Tabs";

afterEach(cleanup);

it("preserves model input when switching panels and resets it for a different provider", () => {
  const editor = (id: string) => <Tabs key={id} items={[
    { value: "connection", label: "连接配置", content: <div /> },
    { value: "models", label: "模型管理", keepMounted: true, content: <input aria-label="模型 ID" /> },
    { value: "advanced", label: "高级设置", content: <div /> },
  ]} />;
  const { rerender } = render(editor("a"));
  const models = () => screen.getByRole("tab", { name: "模型管理" });
  fireEvent.click(models());
  fireEvent.change(screen.getByRole("textbox"), { target: { value: "model-a" } });
  fireEvent.keyDown(models(), { key: "ArrowRight" });
  expect(screen.queryByRole("textbox")).toBeNull();
  expect(screen.getByRole("tab", { name: "高级设置" })).toHaveFocus();
  fireEvent.keyDown(document.activeElement!, { key: "ArrowLeft" });
  expect(screen.getByRole("textbox")).toHaveValue("model-a");
  rerender(editor("b"));
  expect(screen.getByRole("tab", { name: "连接配置" })).toHaveAttribute("aria-selected", "true");
  fireEvent.click(models());
  expect(screen.getByRole("textbox")).toHaveValue("");
});
