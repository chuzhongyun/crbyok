import { expect, test, vi } from "vitest";
import { Client } from "../src/connection/client";
import type { NoiseConnection } from "../src/connection/noise";

test("a missing send receipt terminates the old transport without replay", async () => {
  vi.useFakeTimers();
  try {
    const transport = {
      writable: async () => {},
      send: vi.fn(),
      close: vi.fn(),
    };
    const client = new Client(1, transport as unknown as NoiseConnection);
    const pending = client.request("send", { operation: "timeout-fixture" });
    const rejected = expect(pending).rejects.toThrow("已断开，操作结果未知");
    await vi.advanceTimersByTimeAsync(59999);
    expect(transport.send).toHaveBeenCalledTimes(1);
    expect(transport.close).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(1);
    await rejected;
    expect(transport.close).toHaveBeenCalledTimes(1);
    await expect(client.request("state")).rejects.toThrow("连接已关闭或正忙");
    expect(transport.send).toHaveBeenCalledTimes(1);
  } finally {
    vi.useRealTimers();
  }
});
