import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { Modal } from "../../src/ui/Modal";
import { ConfirmDialog } from "../../src/ui/ConfirmDialog";

afterEach(cleanup);

function click(element: HTMLElement) {
  fireEvent.pointerDown(element);
  fireEvent.pointerUp(element);
  fireEvent.click(element);
}

it.each([false, true])("dismisses only a complete backdrop click (side = %s)", (side) => {
  const close = vi.fn();
  const submit = vi.fn();
  render(<Modal open side={side} title="编辑" onClose={close} onSubmit={submit}>内容</Modal>);
  const dialog = screen.getByRole("dialog");
  const mask = dialog.parentElement!;
  click(dialog);
  click(mask.querySelector<HTMLElement>("[data-tauri-drag-region]")!);
  fireEvent.pointerDown(dialog);
  fireEvent.pointerUp(mask);
  fireEvent.click(mask);
  fireEvent.pointerDown(mask);
  fireEvent.pointerCancel(mask);
  fireEvent.click(mask);
  expect(close).not.toHaveBeenCalled();
  click(mask);
  expect(close).toHaveBeenCalledTimes(1);
  expect(submit).not.toHaveBeenCalled();
});

it("does not dismiss while busy or dismiss a dialog behind a confirmation", () => {
  const close = vi.fn();
  const cancel = vi.fn();
  const confirm = vi.fn();
  const view = (busy: boolean) => (
    <>
      <Modal open title="编辑" onClose={close}>内容</Modal>
      <ConfirmDialog open busy={busy} title="确认" onCancel={cancel} onConfirm={confirm}>继续？</ConfirmDialog>
    </>
  );
  const { rerender } = render(view(true));
  const mask = screen.getByRole("alertdialog").parentElement!;
  click(mask);
  expect(cancel).not.toHaveBeenCalled();
  rerender(view(false));
  click(screen.getByRole("dialog").parentElement!);
  click(mask);
  expect(cancel).toHaveBeenCalledTimes(1);
  expect(confirm).not.toHaveBeenCalled();
  expect(close).not.toHaveBeenCalled();
});
