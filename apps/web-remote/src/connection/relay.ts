import { relayUrl } from "./transport";
import {
  BufferedFrames,
  MAX_FRAME,
  MAX_QUEUED_FRAMES,
  WAIT_MS,
} from "./frames";
class Relay extends BufferedFrames {
  constructor(private socket: WebSocket) {
    super();
    socket.binaryType = "arraybuffer";
    socket.onmessage = (event) =>
      event.data === "unavailable"
        ? this.fail(new Error("Desktop unavailable"))
        : this.push(event.data);
    socket.onerror = socket.onclose = () => this.close();
  }
  protected terminate() {
    this.socket.close();
  }
  async writable() {
    const end = performance.now() + 5000;
    while (this.buffered > 4 * MAX_FRAME) {
      if (this.failure || performance.now() >= end)
        throw new Error("Relay backpressure");
      await new Promise((resolve) => setTimeout(resolve, 10));
    }
  }
  get buffered() {
    return this.socket.bufferedAmount;
  }
  send(data: Uint8Array): void {
    if (this.failure || this.socket.readyState !== WebSocket.OPEN)
      throw this.failure ?? new Error("Relay connection is not open");
    if (
      data.length > MAX_FRAME ||
      this.socket.bufferedAmount > MAX_FRAME * MAX_QUEUED_FRAMES
    ) {
      this.fail(new Error("Relay send queue exceeded"));
      throw this.failure;
    }
    this.socket.send(new Uint8Array(data));
  }
}
export async function openRelay(
  url: string,
  route: string,
  ticket: string,
  signal?: AbortSignal,
) {
  signal?.throwIfAborted();
  const socket = new WebSocket(relayUrl(url)),
    frames = new Relay(socket);
  try {
    await new Promise<void>((resolve, reject) => {
      const finish = (e?: Error) => {
        clearTimeout(timer);
        socket.removeEventListener("close", failed);
        socket.removeEventListener("error", failed);
        socket.removeEventListener("open", opened);
        signal?.removeEventListener("abort", failed);
        if (e) reject(e);
        else resolve();
      };
      const failed = () => finish(new Error("Relay connection failed")),
        opened = () => finish();
      const timer = setTimeout(failed, WAIT_MS);
      signal?.addEventListener("abort", failed, { once: true });
      socket.addEventListener("open", opened);
      socket.addEventListener("error", failed);
      socket.addEventListener("close", failed);
    });
    signal?.throwIfAborted();
    socket.send(route + ticket);
    return frames;
  } catch (e) {
    frames.close();
    throw e;
  }
}
