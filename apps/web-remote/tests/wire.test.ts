import { expect, test } from "vitest";
import { decodeWire, ViewOrder } from "../src/connection/wire";
test("browser never rounds unsafe u64 IDs, including nested data", () => {
  expect(decodeWire('{"id":9007199254740991}')).toEqual({ id: Number.MAX_SAFE_INTEGER });
  expect(() => decodeWire('{"r":{"epoch":18446744073709551615}}')).toThrow();
  expect(() => decodeWire('{"d":[9007199254740993]}')).toThrow();
});
test("web envelope rejects duplicate, old and missing deltas without touching v2", () => {
  const view = new ViewOrder(2);
  expect(view.accept(1, 1)).toBe(false);
  expect(view.accept(2, 1)).toBe(true);
  expect(view.accept(2, 1)).toBe(false);
  expect(() => view.accept(2, 3)).toThrow();
  expect(() => view.accept(2, 2)).toThrow();
});
