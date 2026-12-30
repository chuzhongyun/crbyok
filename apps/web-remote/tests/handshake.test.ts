import { describe, expect, it } from "vitest";
import { relayUrl } from "../src/connection/transport";

describe("relay transport", () => {
  it("rejects insecure WebSocket URLs", () => {
    expect(() => relayUrl("ws://example.test/relay")).toThrow();
    expect(relayUrl("wss://example.test/relay")).toBe("wss://example.test/relay");
  });
});
