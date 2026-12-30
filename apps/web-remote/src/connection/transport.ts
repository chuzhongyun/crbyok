import { tr } from "../i18n";
export function relayUrl(value: string): string {
  const url = new URL(value);
  if (url.protocol !== "wss:" || url.username || url.password) {
    throw new Error("A secure WebSocket URL without credentials is required");
  }
  return url.href;
}

import { ChunkAssembler, CHUNK_BYTES, MAX_MESSAGE_BYTES } from "./chunks";
import { decode, encode } from "./protocol";
import type { NoiseConnection } from "./noise";
const size = CHUNK_BYTES - 12;
export function* frames(id: number, data: Uint8Array) {
  if (
    !data.length ||
    data.length > MAX_MESSAGE_BYTES ||
    !Number.isSafeInteger(id) ||
    id < 1 ||
    id > 0xffffffff
  )
    throw new Error(tr("消息过大或编号无效"));
  const count = Math.ceil(data.length / size);
  for (let index = 0; index < count; index++) {
    const part = data.subarray(index * size, (index + 1) * size);
    const bytes = new Uint8Array(12 + part.length);
    const header = new DataView(bytes.buffer);
    header.setUint32(0, id);
    header.setUint32(4, index);
    header.setUint32(8, count);
    bytes.set(part, 12);
    yield bytes;
  }
}
export class Receiver {
  private serial = 0;
  private current?: { count: number; parts: ChunkAssembler; deadline: number };
  get wait() {
    return this.current
      ? Math.max(1, this.current.deadline - performance.now())
      : 910_000;
  }
  push(bytes: Uint8Array) {
    if (bytes.length <= 12) throw new Error("Invalid frame");
    const header = new DataView(bytes.buffer, bytes.byteOffset, 12);
    const id = header.getUint32(0),
      index = header.getUint32(4),
      count = header.getUint32(8);
    if (
      id !== this.serial + 1 ||
      (index + 1 < count && bytes.length !== CHUNK_BYTES)
    )
      throw new Error("Unexpected frame");
    const now = performance.now();
    this.current ??= {
      count,
      parts: new ChunkAssembler(count, now, size),
      deadline: now + 30000,
    };
    if (this.current.count !== count) throw new Error("Unexpected count");
    const data = this.current.parts.add(index, bytes.subarray(12), now);
    if (data) {
      this.serial = id;
      this.current = undefined;
      return decode(data);
    }
  }
}
export async function transmit(
  socket: NoiseConnection,
  id: number,
  m: string,
  p: object,
) {
  const start = performance.now();
  for (const bytes of frames(id, encode({ id, m, p }))) {
    await socket.writable();
    if (performance.now() - start > 30000) throw new Error(tr("发送超时"));
    socket.send(bytes);
  }
}
