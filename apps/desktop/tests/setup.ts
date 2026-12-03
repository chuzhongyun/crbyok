import "@testing-library/jest-dom/vitest";
import { cleanup } from "@testing-library/react";
import { afterEach } from "vitest";

afterEach(() => {
  cleanup();
  localStorage.clear();
  document.documentElement.removeAttribute("data-theme");
  document.documentElement.removeAttribute("data-mode");
});

// jsdom implements neither observer, and TanStack Virtual never renders a row
// until it has seen a non-zero viewport.
class ResizeObserverStub {
  constructor(private readonly callback: ResizeObserverCallback) {}

  observe(target: Element) {
    const rect = target.getBoundingClientRect();
    this.callback(
      [{ target, contentRect: rect } as unknown as ResizeObserverEntry],
      this as unknown as ResizeObserver,
    );
  }

  unobserve() {}
  disconnect() {}
}

class IntersectionObserverStub {
  observe() {}
  unobserve() {}
  disconnect() {}
  takeRecords(): IntersectionObserverEntry[] {
    return [];
  }
}

for (const target of [globalThis, window]) {
  Object.defineProperty(target, "ResizeObserver", {
    configurable: true,
    value: target.ResizeObserver ?? ResizeObserverStub,
  });
  Object.defineProperty(target, "IntersectionObserver", {
    configurable: true,
    value: target.IntersectionObserver ?? IntersectionObserverStub,
  });
}
Object.defineProperty(window, "matchMedia", {
  configurable: true,
  writable: true,
  value:
    globalThis.matchMedia ??
    ((query: string) =>
      ({
        matches: false,
        media: query,
        onchange: null,
        addListener: () => {},
        removeListener: () => {},
        addEventListener: () => {},
        removeEventListener: () => {},
        dispatchEvent: () => false,
      }) as MediaQueryList),
});

Element.prototype.scrollTo = Element.prototype.scrollTo ?? (() => {});
