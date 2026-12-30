import { tr } from "../i18n";
import type { SessionView, LinkSessionItem } from "@crbyok/remote-ui";
import init from "../connection/generated/remote_mirror";
import type { Client } from "../connection/client";
import { Mirror, type Delta } from "./mirror";

let serial = 0;
export class Subscription {
  private mirror?: Mirror;
  private off?: () => void;
  private stopped = false;
  private last?: SessionView;
  private recovering = false;
  private paging = false;
  constructor(
    private client: Client,
    private sid: string,
    private epoch: number,
    private show: (view?: SessionView, error?: string) => void,
  ) {}
  private display(v: SessionView) {
    if (v.hydrated) this.recovering = false;
    this.last = v;
    this.show(v);
  }
  private reset() {
    this.off?.();
    this.mirror?.dispose();
    this.mirror = undefined;
    this.last = undefined;
    this.show();
  }
  private resync() {
    if (this.stopped) return;
    if (this.recovering) {
      this.stop();
      this.show(undefined, tr("会话已变化，请重新同步"));
      return;
    }
    this.recovering = true;
    this.reset();
    void this.start();
  }
  async start() {
    let opening: Mirror | undefined;
    try {
      await init();
      if (this.stopped) return;
      const mirror = (this.mirror = new Mirror(
        this.client.id,
        this.sid,
        ++serial,
      ));
      opening = mirror;
      this.off = this.client.listen((event, data) => {
        if (event !== "session" || this.mirror !== mirror) return;
        try {
          const v = mirror.push(data as Delta);
          if (v) this.display(v);
        } catch {
          this.resync();
        }
      });
      const delta = await this.client.request<Delta>("open", {
        session: this.sid,
        epoch: this.epoch,
        serial: mirror.serial,
        window: 40,
      });
      if (this.mirror !== mirror || this.stopped) return;
      try {
        this.display(mirror.open(delta));
      } catch {
        this.resync();
      }
    } catch {
      if (!this.stopped && this.mirror === opening) {
        this.stop();
        this.show(undefined, tr("打开会话失败，请重新同步"));
      }
    }
  }
  async earlier() {
    const m = this.mirror,
      v = this.last;
    if (!m || !v?.hydrated || this.paging || !v.earlier) return;
    this.paging = true;
    try {
      const params = { session: this.sid, epoch: this.epoch, serial: m.serial };
      if (m.windowed) {
        const result = await this.client.request<{
          items: LinkSessionItem[];
          earlier: boolean;
        }>("earlier", { ...params, count: 50 });
        if (this.mirror === m)
          this.display(m.prepend(result.items, result.earlier));
      } else {
        const result = await this.client.request<{
          items: LinkSessionItem[];
          before: number;
        }>("history", { ...params, before: v.before });
        if (this.mirror === m)
          this.display(m.history(result.items, result.before));
      }
    } catch {
      if (this.mirror === m) this.resync();
    } finally {
      this.paging = false;
    }
  }
  stop() {
    this.stopped = true;
    if (this.mirror)
      void this.client
        .request("close", { session: this.sid, serial: this.mirror.serial })
        .catch(() => {});
    this.reset();
  }
}
