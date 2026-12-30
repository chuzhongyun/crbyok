import { test, expect } from "vitest";
import { retryMs, wait } from "../src/connection/reconnect";
import { Receiver, frames } from "../src/connection/transport";
import { encode } from "../src/connection/protocol";
test("explicit disconnect interrupts bounded reconnect backoff", async () => {
  expect(retryMs(0, 0)).toBe(250);
  expect(retryMs(40, 1)).toBe(30000);
  const ctl = new AbortController();
  const pending = wait(1000, ctl.signal);
  ctl.abort();
  await expect(pending).rejects.toThrow();
});
test("sequential assembly never reuses a partial response on a new connection", () => {
  const value = { r: "文".repeat(40000) };
  const data = [...frames(1, encode(value))];
  const r = new Receiver();
  expect(r.push(data[0])).toBeUndefined();
  expect(() => new Receiver().push(data[1])).toThrow();
  expect(r.push(data[1])).toBeUndefined();
  expect(r.push(data[2])).toEqual(value);
  expect(() => r.push(data[0])).toThrow();
});
