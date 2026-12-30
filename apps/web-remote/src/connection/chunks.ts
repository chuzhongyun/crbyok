export const CHUNK_BYTES = 48 * 1024;
export const MAX_MESSAGE_BYTES = 16 * 1024 * 1024;

export function splitPayload(data: Uint8Array): Uint8Array[] {
  if (data.length > MAX_MESSAGE_BYTES)
    throw new Error("Message exceeds size limit");
  if (!data.length) return [data];
  const result: Uint8Array[] = [];
  for (let offset = 0; offset < data.length; offset += CHUNK_BYTES)
    result.push(data.slice(offset, offset + CHUNK_BYTES));
  return result;
}

export class ChunkAssembler {
  private parts: Uint8Array[] = [];
  private length = 0;
  private finished = false;
  constructor(
    private readonly total: number,
    private readonly startedAt: number,
    private readonly size = CHUNK_BYTES,
  ) {
    if (
      !Number.isSafeInteger(size) ||
      size < 1 ||
      size > CHUNK_BYTES ||
      !Number.isSafeInteger(total) ||
      total < 1 ||
      total > Math.ceil(MAX_MESSAGE_BYTES / size)
    )
      throw new Error("Invalid chunk count");
  }
  add(index: number, data: Uint8Array, now: number): Uint8Array | undefined {
    if (
      this.finished ||
      !Number.isFinite(now) ||
      now < this.startedAt ||
      now - this.startedAt > 30_000
    ) {
      this.parts = [];
      this.finished = true;
      throw new Error("Chunk assembly expired");
    }
    if (
      index !== this.parts.length ||
      index >= this.total ||
      data.length > this.size ||
      this.length + data.length > MAX_MESSAGE_BYTES
    )
      throw new Error("Invalid chunk");
    this.parts.push(data.slice());
    this.length += data.length;
    if (this.parts.length < this.total) return undefined;
    const result = new Uint8Array(this.length);
    let offset = 0;
    for (const part of this.parts) {
      result.set(part, offset);
      offset += part.length;
    }
    this.parts = [];
    this.finished = true;
    return result;
  }
}
