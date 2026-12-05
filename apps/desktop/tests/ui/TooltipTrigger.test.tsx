import { useState } from "react";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { TooltipProvider, useTooltip } from "../../src/ui/Tooltip";
import { TooltipTrigger } from "../../src/ui/TooltipTrigger";

function HoverButton({ onOpen }: { onOpen?: () => void }) {
  const [mounted, setMounted] = useState(true);
  if (!mounted) return <div data-testid="details-view">详情页</div>;
  return (
    <TooltipTrigger label="查看详情">
      <button
        type="button"
        onClick={() => {
          onOpen?.();
          setMounted(false);
        }}
      >
        打开
      </button>
    </TooltipTrigger>
  );
}

describe("TooltipTrigger", () => {
  it("immediately dismisses tooltip when trigger is clicked and unmounts during navigation", async () => {
    render(
      <TooltipProvider>
        <HoverButton />
      </TooltipProvider>,
    );

    const button = screen.getByRole("button", { name: "打开" });
    fireEvent.pointerMove(button, { pointerType: "mouse", buttons: 0 });
    expect(await screen.findByRole("tooltip")).toHaveTextContent("查看详情");

    fireEvent.pointerDown(button);
    fireEvent.click(button);

    expect(screen.getByTestId("details-view")).toBeInTheDocument();
    expect(screen.queryByRole("tooltip")).not.toBeInTheDocument();
  });

  it("dismisses tooltip immediately when the trigger unmounts without pointer leave (e.g. list refresh)", async () => {
    const { rerender } = render(
      <TooltipProvider>
        <TooltipTrigger label="查看详情">
          <button type="button">行操作</button>
        </TooltipTrigger>
      </TooltipProvider>,
    );

    const button = screen.getByRole("button", { name: "行操作" });
    fireEvent.pointerMove(button, { pointerType: "mouse", buttons: 0 });
    expect(await screen.findByRole("tooltip")).toHaveTextContent("查看详情");

    rerender(
      <TooltipProvider>
        <div data-testid="empty-list" />
      </TooltipProvider>,
    );

    await waitFor(() => {
      expect(screen.queryByRole("tooltip")).not.toBeInTheDocument();
    });
  });

  it("dismisses tooltip if its DOM anchor is detached externally", async () => {
    const externalHost = document.createElement("div");
    const externalButton = document.createElement("button");
    externalHost.appendChild(externalButton);
    document.body.appendChild(externalHost);

    function DirectTrigger() {
      const { show } = useTooltip();
      return (
        <button
          type="button"
          onClick={() =>
            show(
              {
                contextElement: externalButton,
                getBoundingClientRect: () => externalButton.getBoundingClientRect(),
              },
              "external-tip",
              "查看详情",
            )
          }
        >
          触发
        </button>
      );
    }

    render(
      <TooltipProvider>
        <DirectTrigger />
      </TooltipProvider>,
    );

    fireEvent.click(screen.getByRole("button", { name: "触发" }));
    expect(await screen.findByRole("tooltip")).toHaveTextContent("查看详情");

    externalButton.remove();

    await waitFor(() => {
      expect(screen.queryByRole("tooltip")).not.toBeInTheDocument();
    });
    externalHost.remove();
  });
});
