import { render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { ErrorBoundary } from "../../src/app/ErrorBoundary";

function Broken(): never {
  throw new Error("render exploded");
}

it("shows the failure instead of an empty window and recovers on navigation", () => {
  const logged = vi.spyOn(console, "error").mockImplementation(() => {});

  const { rerender } = render(
    <ErrorBoundary resetKey="/calls">
      <Broken />
    </ErrorBoundary>,
  );

  const alert = screen.getByRole("alert");
  expect(alert).toHaveTextContent("render exploded");
  expect(screen.getByRole("button", { name: "刷新窗口" })).toBeInTheDocument();

  rerender(
    <ErrorBoundary resetKey="/models">
      <p>recovered page</p>
    </ErrorBoundary>,
  );

  expect(screen.getByText("recovered page")).toBeInTheDocument();
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  logged.mockRestore();
});
