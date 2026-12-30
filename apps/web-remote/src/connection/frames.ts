export const MAX_FRAME = 48 * 1024 + 16;
export const MAX_QUEUED_FRAMES = 8;
export const WAIT_MS = 15_000;

export interface Frames {
  readonly buffered: number;
  send(data: Uint8Array): void;
  receive(wait?: number): Promise<Uint8Array>;
  close(): void;
  writable(signal?: AbortSignal): Promise<void>;
}
export abstract class BufferedFrames implements Frames {
  abstract get buffered(): number;
  abstract send(data: Uint8Array): void;
  abstract writable(signal?: AbortSignal): Promise<void>;
  protected abstract terminate(): void;
  close() {
    this.fail(new Error("Connection closed"));
  }
  private queue: Uint8Array[] = [];
  private waiter:
    | {
        resolve(value: Uint8Array): void;
        reject(error: Error): void;
        timer: ReturnType<typeof setTimeout>;
      }
    | undefined;
  protected failure: Error | undefined;

  protected push(data: unknown) {
    if (this.failure) return;
    if (
      !(data instanceof ArrayBuffer) ||
      !data.byteLength ||
      data.byteLength > MAX_FRAME
    )
      return this.fail(new Error("Invalid binary frame"));
    const frame = new Uint8Array(data);
    if (this.waiter) {
      const waiter = this.waiter;
      this.waiter = undefined;
      clearTimeout(waiter.timer);
      waiter.resolve(frame);
    } else if (this.queue.length < MAX_QUEUED_FRAMES) this.queue.push(frame);
    else this.fail(new Error("Relay queue exceeded"));
  }
  protected fail(error: Error): void {
    if (this.failure) return;
    this.failure = error;
    this.queue = [];
    if (this.waiter) {
      const waiter = this.waiter;
      this.waiter = undefined;
      clearTimeout(waiter.timer);
      waiter.reject(error);
    }
    this.terminate();
  }
  receive(wait = WAIT_MS): Promise<Uint8Array> {
    if (this.failure) return Promise.reject(this.failure);
    const next = this.queue.shift();
    if (next) return Promise.resolve(next);
    if (this.waiter)
      return Promise.reject(new Error("Concurrent reads are not allowed"));
    return new Promise((resolve, reject) => {
      const timer = setTimeout(
        () => this.fail(new Error("Relay read timed out")),
        wait,
      );
      this.waiter = { resolve, reject, timer };
    });
  }
}
