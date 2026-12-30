import { tr } from "../i18n";
import type { LinkSessionItem, SessionView } from "@crbyok/remote-ui";
import { WebMirror } from "../connection/generated/remote_mirror";
import { decodeWire, ViewOrder } from "../connection/wire";
export type Delta = {
  session_id: string;
  serial: number;
  seq?: number;
  partial: boolean;
  start: number;
  hydrated?: boolean;
  before?: number;
};
export function full(d: Delta, sid: string, serial: number) {
  return (
    d?.session_id === sid &&
    d.serial === serial &&
    d.partial === false &&
    d.start === 0 &&
    typeof d.hydrated === "boolean"
  );
}
export class Mirror {
  private wasm: WebMirror;
  private order: ViewOrder;
  private snapshot?: SessionView;
  private local = 0;
  private older: LinkSessionItem[] = [];
  constructor(
    readonly connection: number,
    readonly sid: string,
    readonly serial: number,
  ) {
    this.wasm = new WebMirror(sid);
    this.order = new ViewOrder(serial);
  }
  dispose() {
    this.wasm.free();
  }
  private update(json: string, before: number, hydrated: boolean) {
    const view = decodeWire(json) as SessionView;
    this.snapshot = {
      ...view,
      connection_id: this.connection,
      serial: this.serial,
      seq: ++this.local,
      hydrated,
      before,
    };
    return this.view();
  }
  open(d: Delta) {
    if (!full(d, this.sid, this.serial))
      throw new Error(tr("需要完整会话快照"));
    this.older = [];
    return this.update(
      this.wasm.apply_view(JSON.stringify(d)),
      d.before ?? 0,
      d.hydrated === true,
    );
  }
  push(d: Delta) {
    if (d.serial !== this.serial || d.session_id !== this.sid) return;
    if (!this.snapshot) throw new Error(tr("未打开会话"));
    if (!this.order.accept(d.serial, d.seq!)) return;
    if (d.partial === false) return this.open(d);
    if (d.partial !== true) throw new Error(tr("增量无效"));
    return this.update(
      this.wasm.apply_view(JSON.stringify(d)),
      this.snapshot.before,
      this.snapshot.hydrated,
    );
  }
  prepend(items: LinkSessionItem[], earlier: boolean) {
    if (!this.snapshot || typeof earlier !== "boolean" || !Array.isArray(items))
      throw new Error(tr("无效的历史记录"));
    return this.update(
      this.wasm.prepend(JSON.stringify(items), earlier),
      this.snapshot.before,
      this.snapshot.hydrated,
    );
  }
  history(items: LinkSessionItem[], before: number) {
    if (
      !this.snapshot ||
      !Array.isArray(items) ||
      !Number.isSafeInteger(before) ||
      before < 0 ||
      before >= this.snapshot.before
    )
      throw new Error(tr("历史记录已变化"));
    const seen = new Set(
      [...this.older, ...this.snapshot.items].map((item) => item.id),
    );
    this.older = [
      ...items.filter((item) => {
        if (seen.has(item.id)) return false;
        seen.add(item.id);
        return true;
      }),
      ...this.older,
    ];
    this.snapshot.before = before;
    this.snapshot.seq = ++this.local;
    return this.view();
  }
  get windowed() {
    return this.snapshot?.earlier;
  }
  private view() {
    const v = this.snapshot!;
    return {
      ...v,
      items: this.older.length ? [...this.older, ...v.items] : v.items,
      earlier: v.earlier || v.before > 0,
    };
  }
}
