import { render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { VirtualList } from "../../src/ui/VirtualList";

function viewport(height: number): DOMRect {
  return {
    x: 0,
    y: 0,
    top: 0,
    left: 0,
    right: 800,
    bottom: height,
    width: 800,
    height,
    toJSON: () => ({}),
  };
}

it("renders a window of a long list instead of every row", () => {
  // jsdom reports zero geometry for every element. Give the scroll element a
  // viewport and the rows a fixed height, then assert the list still windows.
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(600);
  vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(800);
  vi.spyOn(HTMLElement.prototype, "offsetWidth", "get").mockReturnValue(800);
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
    return viewport(this.dataset.index === undefined ? 600 : 40);
  });
  vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockImplementation(function (this: HTMLElement) {
    return this.dataset.index === undefined ? 600 : 40;
  });
  const items = Array.from({ length: 400 }, (_, index) => ({ id: `item-${index}` }));

  render(
    <VirtualList items={items} itemKey="id" estimatedItemHeight={40} className="list">
      {(item) => <div data-testid="row">{item.id}</div>}
    </VirtualList>,
  );

  const rows = screen.getAllByTestId("row");
  expect(rows.length).toBeGreaterThan(0);
  expect(rows.length).toBeLessThan(items.length);
  expect(screen.getByText("item-0")).toBeInTheDocument();
});

it("renders the empty state without a scroll container", () => {
  render(
    <VirtualList items={[]} itemKey="id" empty={<p>nothing here</p>}>
      {() => null}
    </VirtualList>,
  );

  expect(screen.getByText("nothing here")).toBeInTheDocument();
});

it("keeps DOM node count strictly bounded for 100,000 rows", () => {
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(600);
  vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(800);
  vi.spyOn(HTMLElement.prototype, "offsetWidth", "get").mockReturnValue(800);
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
    return viewport(this.dataset.index === undefined ? 600 : 36);
  });
  vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockImplementation(function (this: HTMLElement) {
    return this.dataset.index === undefined ? 600 : 36;
  });

  const items = Array.from({ length: 100_000 }, (_, index) => ({ id: `row-${index}` }));
  const startedAt = performance.now();

  render(
    <VirtualList items={items} itemKey="id" estimatedItemHeight={36} className="list">
      {(item) => <div data-testid="row-100k">{item.id}</div>}
    </VirtualList>,
  );

  const elapsedMs = performance.now() - startedAt;
  const rows = screen.getAllByTestId("row-100k");
  expect(rows.length).toBeGreaterThan(0);
  expect(rows.length).toBeLessThan(60);
  expect(screen.getByText("row-0")).toBeInTheDocument();
  expect(elapsedMs).toBeLessThan(2000);
});
