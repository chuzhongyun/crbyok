import { describe, expect, it } from "vitest";
import { CHUNK_BYTES, MAX_MESSAGE_BYTES, splitPayload, ChunkAssembler } from "../src/connection/chunks";

describe("message chunks", () => {
  it("preserves bytes while limiting each chunk to 48 KiB", () => {
    const data = Uint8Array.from({ length: CHUNK_BYTES * 2 + 7 }, (_, i) => i % 251);
    const chunks = splitPayload(data);
    expect(chunks.map(chunk => chunk.length)).toEqual([CHUNK_BYTES, CHUNK_BYTES, 7]);
    expect(Uint8Array.from(chunks.flatMap(chunk => Array.from(chunk)))).toEqual(data);
  });
  it("assembles in order and rejects replay or expiry", () => {
    const assembler = new ChunkAssembler(2, 100);
    expect(assembler.add(0, Uint8Array.of(1, 2), 101)).toBeUndefined();
    expect(assembler.add(1, Uint8Array.of(3), 102)).toEqual(Uint8Array.of(1, 2, 3));
    expect(() => assembler.add(1, Uint8Array.of(3), 103)).toThrow();
    const expired = new ChunkAssembler(2, 0);
    expect(expired.add(0, Uint8Array.of(1), 1)).toBeUndefined();
    expect(() => expired.add(1, Uint8Array.of(2), 30_001)).toThrow();
  });
  it("rejects a message over the total size limit", () => {
    expect(() => splitPayload(new Uint8Array(MAX_MESSAGE_BYTES + 1))).toThrow();
  });
});
