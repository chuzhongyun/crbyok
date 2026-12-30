import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ModelSelect, type ModelSelectOption } from "../../src/ui/ModelSelect";

const floatingState = vi.hoisted(() => ({
  availableHeight: 540,
  availableWidth: 640,
  referenceWidth: 210,
}));

vi.mock("@floating-ui/dom", () => ({
  offset: () => ({ name: "offset" }),
  flip: () => ({ name: "flip" }),
  shift: () => ({ name: "shift" }),
  size: (options: { apply?: (args: unknown) => void }) => ({ name: "size", apply: options.apply }),
  autoUpdate: (_ref: Element, _floating: HTMLElement, update: () => void) => {
    update();
    return () => {};
  },
  computePosition: async (
    _ref: Element,
    _floating: HTMLElement,
    config: { strategy?: string; middleware?: Array<{ name?: string; apply?: (args: unknown) => void }> },
  ) => {
    expect(config.strategy).toBe("fixed");
    const sizeMiddleware = config.middleware?.find((item) => item.name === "size");
    sizeMiddleware?.apply?.({
      rects: { reference: { width: floatingState.referenceWidth, height: 32 } },
      availableWidth: floatingState.availableWidth,
      availableHeight: floatingState.availableHeight,
    });
    return { x: 100, y: 60 };
  },
}));

const manyOptions: ModelSelectOption[] = Array.from({ length: 20 }, (_, index) => ({
  value: `model-${index}`,
  label: `Model ${index}`,
  group: index < 10 ? "Group A" : "Group B",
}));

afterEach(() => {
  cleanup();
  floatingState.availableHeight = 540;
  floatingState.availableWidth = 640;
  floatingState.referenceWidth = 210;
});

describe("ModelSelect", () => {
  it("keeps the field name accessible without repeating it beside a selected model", () => {
    render(<ModelSelect mode="single" label="默认模型" options={manyOptions} value={manyOptions[0].value} onChange={() => {}} />);
    const trigger = screen.getByRole("button", { name: /默认模型/ });
    expect(trigger.textContent).toBe(manyOptions[0].label);
  });

  it("distinguishes an empty routing group from an unfiltered list", () => {
    render(<ModelSelect mode="multiple" label="选择成员" emptyLabel="未选择" options={manyOptions} value={[]} onChange={() => {}} />);
    expect(screen.getByRole("button").textContent).toContain("未选择");
  });

  it("dismisses with Escape before options mount and returns focus to the trigger", () => {
    render(<ModelSelect mode="single" label="模型" options={[]} value="" onChange={() => {}} />);
    const trigger = screen.getByRole("button");
    fireEvent.click(trigger);
    expect(screen.getByRole("listbox")).toBeInTheDocument();
    fireEvent.keyDown(trigger, { key: "Escape" });
    expect(screen.queryByRole("listbox")).toBeNull();
    expect(trigger).toHaveFocus();
  });

  it("caps menu height and subtracts menu chrome so the listbox never clips at the bottom", async () => {
    render(
      <ModelSelect
        mode="single"
        label="模型"
        value=""
        options={manyOptions}
        onChange={() => {}}
      />,
    );

    fireEvent.click(screen.getByRole("button"));

    const listbox = await screen.findByRole("listbox");
    const menu = listbox.parentElement as HTMLElement;
    await waitFor(() => {
      expect(menu.style.maxHeight).toBe("320px");
    });
    expect(menu.style.width).toBe("240px");
    expect(listbox.style.height).toBe("310px");
  });

  it("reserves room for the multi-select footer and shrinks inside short viewports", async () => {
    floatingState.availableHeight = 190;
    render(
      <ModelSelect
        mode="multiple"
        label="模型"
        value={[]}
        options={manyOptions}
        onChange={() => {}}
      />,
    );

    fireEvent.click(screen.getByRole("button"));

    const listbox = await screen.findByRole("listbox");
    const menu = listbox.parentElement as HTMLElement;
    await waitFor(() => {
      expect(menu.style.maxHeight).toBe("190px");
    });
    expect(listbox.style.height).toBe("142px");
  });
});
