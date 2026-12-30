import { tr } from "../i18n";
import type { LinkStateSnapshot } from "@crbyok/remote-ui";
import { Receiver, transmit } from "./transport";
import { decode } from "./protocol";
import type { NoiseConnection } from "./noise";

type Pending = {
  timer: ReturnType<typeof setTimeout>;
  resolve: (v: unknown) => void;
  reject: (e: Error) => void;
};
type Reply = {
  id?: number;
  e?: { code: string; message: string };
  r?: unknown;
  ev?: string;
  d?: unknown;
};
export class RemoteError extends Error {
  constructor(
    readonly code: string,
    message: string,
  ) {
    super(message);
  }
}
export class Client {
  private pending = new Map<number, Pending>();
  private serial = 0;
  private closed = false;

  private events = new Set<(ev: string, value: unknown) => void>();
  constructor(
    readonly id: number,
    private socket: NoiseConnection,
  ) {}
  listen(cb: (ev: string, value: unknown) => void) {
    this.events.add(cb);
    return () => {
      this.events.delete(cb);
    };
  }
  async run() {
    const receiver = new Receiver();
    try {
      for (;;) {
        const bytes = await this.socket.receive(receiver.wait);
        if (bytes[0] === 123) {
          const ack = decode(bytes) as Record<string, unknown>;
          if (ack.kind === "disconnected" && ack.protocol === 2)
            return "disconnected";
          throw new Error("invalid");
        }
        const msg = receiver.push(bytes) as Reply | undefined;
        if (msg === undefined) continue;
        if (typeof msg.ev === "string") {
          this.events.forEach((cb) => cb(msg.ev!, msg.d));
          continue;
        }
        const p = msg.id && this.pending.get(msg.id);
        if (!p) throw new Error("Unexpected response");
        clearTimeout(p.timer);
        this.pending.delete(msg.id!);
        if (msg.e) p.reject(new RemoteError(msg.e.code, msg.e.message));
        else p.resolve(msg.r);
      }
    } finally {
      this.close();
    }
  }
  request<T>(method: string, params: object = {}): Promise<T> {
    if (this.closed || this.pending.size >= 3)
      return Promise.reject(new Error(tr("连接已关闭或正忙")));
    const id = ++this.serial;
    return new Promise<T>((resolve, reject) => {
      const timer = setTimeout(() => this.close(), 60_000);
      this.pending.set(id, { timer, resolve: (v) => resolve(v as T), reject });
      void transmit(this.socket, id, method, params).catch(() => this.close());
    });
  }
  snapshot() {
    return this.request<LinkStateSnapshot>("state");
  }
  close() {
    this.closed = true;
    this.socket.close();
    this.events.clear();
    this.pending.forEach((p) => {
      clearTimeout(p.timer);
      p.reject(new Error(tr("已断开，操作结果未知")));
    });
    this.pending.clear();
  }
}
