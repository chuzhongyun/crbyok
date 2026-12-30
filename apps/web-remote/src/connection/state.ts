import { withSessionLock, confirmedSession } from "../auth/session";
import { Drafts } from "../session/drafts";
import type { LinkStateSnapshot } from "@crbyok/remote-ui";
import { Client } from "./client";
import { authorization, type Grant } from "./protocol";
import {
  dial,
  request,
  restore,
  forget,
  enroll,
  scope,
  HttpError,
  type Computer,
  type Me,
} from "./account";
import { exclusively, wait, retryMs } from "./reconnect";
import type { NoiseConnection } from "./noise";

export const statuses = {
  idle: "请登录",
  ready: "选择电脑",
  contacting: "正在联系平台",
  unavailable: "平台暂不可用",
  offline: "电脑不可达",
  verifying: "正在验证身份",
  invalid: "设备证明或恢复文件无效",
  revoked: "授权已失效",
  syncing: "正在同步",
  read: "只读",
  write: "可操作",
  retry: "正在重新连接",
  busy: "其他标签页正在连接此电脑",
  storage: "无法读取安全存储，请检查浏览器设置",
  trust: "登记此浏览器",
  pending: "退出尚未确认，联网后重试",
  limited: "请求过于频繁，请稍后重试",
  expired: "请重新登录并验证身份",
  unsupported: "请使用支持安全连接和标签页锁的 HTTPS 浏览器",
  disconnected: "已断开，请重新连接",
  changed: "授权已更新，请重新选择电脑",
} as const;
type Status = keyof typeof statuses;
export type Live = {
  client: Client;
  grant: Grant;
  snapshot: LinkStateSnapshot;
  path: "direct" | "relay" | "fallback";
  setupMs: number;
};
type Device = Computer & { alias: string; route: string };
type State = {
  me?: Me;
  status: Status;
  devices: Device[];
  current?: Device;
  live?: Live;
  active: boolean;
  trusted: boolean;
  failed: boolean;
};
function failed(e: unknown): Status {
  if (e instanceof HttpError)
    return (
      (
        {
          401: "expired",
          403: "revoked",
          404: "disconnected",
          409: "changed",
          429: "limited",
        } as Record<number, Status>
      )[e.status] ?? "unavailable"
    );
  if (
    e instanceof Error &&
    ["busy", "invalid", "storage", "offline"].includes(e.message)
  )
    return e.message as Status;
  if (e instanceof Error && e.message === "Peer identity mismatch")
    return "invalid";
  return "unavailable";
}
const initial: State = {
  status: "contacting",
  devices: [],
  trusted: false,
  active: false,
  failed: false,
};
const pending = "crbyok.pendingLogout";
export class Connection {
  readonly drafts = new Drafts();
  dirty = () => this.drafts.dirty();
  private listeners = new Set<() => void>();
  private state = initial;
  private attempt?: AbortController;
  private query?: AbortController;
  private socket?: NoiseConnection;
  private generation = 0;
  private channel =
    typeof BroadcastChannel === "undefined"
      ? undefined
      : new BroadcastChannel("crbyok.web.account");
  private blockedUntil = 0;
  constructor(private awaitingLogin = false) {
    if (this.channel)
      this.channel.onmessage = ({ data }) => {
        if (data === "permissions-changed" && this.state.active) {
          void this.verifyActive();
          return;
        }
        if (data === "registered" && this.state.active) return;
        if (data === "session-ready") {
          if (!this.state.active) void this.refresh();
          else void this.verifyActive();
          return;
        }
        this.reset();
        void this.refresh();
      };
    void this.refresh();
  }
  subscribe = (cb: () => void) => {
    this.listeners.add(cb);
    return () => {
      this.listeners.delete(cb);
    };
  };
  get = () => this.state;
  private update(change: Partial<State>) {
    this.state = { ...this.state, ...change };
    this.listeners.forEach((cb) => cb());
  }
  private reset(keepDrafts = false) {
    if (!keepDrafts) this.drafts.reset();
    this.attempt?.abort();
    this.query?.abort();
    this.socket?.close();
    this.socket = undefined;
    this.update({
      ...initial,
      current: undefined,
      live: undefined,
      me: undefined,
    });
  }
  private checking?: Promise<void>;
  private async verifyActive() {
    const current = this.state.me;
    if (!current) return;
    try {
      const latest = await request<Me>("me");
      if (
        latest.account_id === current.account_id &&
        latest.csrf === current.csrf
      ) {
        const pc = this.state.current;
        if (!pc) return;
        const devices = await request<Computer[]>("computers");
        if (
          pc !== this.state.current ||
          devices.some(
            (d) =>
              d.id === pc.id &&
              d.allowed !== false &&
              !d.paused &&
              d.policy === pc.policy &&
              d.grant === pc.grant,
          )
        )
          return;
      }
    } catch (e) {
      if (!(e instanceof HttpError && e.status === 401)) return;
    }
    if (current !== this.state.me) return;
    this.reset();
    await this.readDirectory();
  }
  refresh = async () => {
    if (this.checking && !this.query?.signal.aborted) return this.checking;
    const job = this.state.active ? this.verifyActive() : this.readDirectory();
    this.checking = job;
    try {
      await job;
    } finally {
      if (this.checking === job) this.checking = undefined;
    }
  };
  private readDirectory = async () => {
    if (this.state.active || document.hidden || Date.now() < this.blockedUntil)
      return;
    this.query?.abort();
    const { signal } = (this.query = new AbortController());
    try {
      let trusted = false,
        storage = false;
      const me = await withSessionLock(async () => {
        let me = await confirmedSession(
          () => request<Me>("me", undefined, undefined, signal),
          this.awaitingLogin,
          (e) => e instanceof HttpError && e.status === 401 && !signal.aborted,
        );
        this.awaitingLogin = false;
        signal.throwIfAborted();
        // A different login must never inherit an offline logout.
        const queued = localStorage.getItem(pending);
        if (queued && queued !== scope(me, me.browser_id ?? ""))
          localStorage.removeItem(pending);
        if (queued === scope(me, me.browser_id ?? "")) {
          await request("/auth/logout", me);
          this.channel?.postMessage("session-ended");
          localStorage.removeItem(pending);
          this.reset();
          this.update({ status: "idle" });
          return;
        }

        if (this.state.me && this.state.me.account_id !== me.account_id) {
          this.drafts.reset();
          this.update({ devices: [], me: undefined, trusted: false });
        }

        try {
          trusted = await restore(me, signal);
        } catch (e) {
          if (e instanceof HttpError) throw e;
          storage = true;
        }
        if (trusted && !me.browser_id)
          me = await request<Me>("me", undefined, undefined, signal);
        return me;
      }, signal);
      if (!me) return;
      signal.throwIfAborted();
      const rows = await request<Computer[]>(
        "computers",
        undefined,
        undefined,
        signal,
      );
      signal.throwIfAborted();
      const devices = rows.map((pc) => ({
        ...pc,
        alias: pc.label,
        route: JSON.stringify([
          scope(me, me.browser_id ?? ""),
          pc.id,
          pc.policy,
          pc.grant ?? null,
        ]),
      }));
      this.drafts.retain(
        new Set(
          trusted
            ? devices
                .filter((d) => !d.paused && d.allowed !== false)
                .map((d) => d.route)
            : [],
        ),
      );
      const changed = this.state.me?.csrf !== me.csrf;
      this.update({
        me,
        trusted,
        devices,
        failed: false,
        status: storage ? "storage" : trusted ? "ready" : "trust",
      });
      if (changed) this.channel?.postMessage("session-ready");
    } catch (e) {
      if (signal.aborted) return;
      // A network loss may race the refresh immediately after disconnect.
      // Hide directory data but keep the local sign-out action reachable.
      const previous = this.state.me;
      const reason = failed(e);
      this.reset(reason === "unavailable" || reason === "limited");
      if (e instanceof HttpError && e.status === 401) {
        localStorage.removeItem(pending);
        this.awaitingLogin = false;
        this.update({ status: "idle" });
      } else {
        this.update({
          failed: true,
          me: failed(e) === "unavailable" ? previous : undefined,
          status: localStorage.getItem(pending) ? "pending" : failed(e),
        });
        if (failed(e) === "limited") this.blockedUntil = Date.now() + 30000;
      }
    }
  };
  enrollmentChanged = async () => {
    this.channel?.postMessage("registered");
    await this.refresh();
  };
  register = async (file: File, label: string) => {
    const me = this.state.me;
    if (!me) return;
    this.query?.abort();
    this.update({ status: "verifying" });
    try {
      await withSessionLock(async () => {
        const current = await request<Me>("me");
        if (current.account_id !== me.account_id || current.csrf !== me.csrf)
          throw new HttpError(409);
        await enroll(me, file, label);
      });
      this.channel?.postMessage("registered");
      await this.refresh();
    } catch (e) {
      this.update({ status: e instanceof HttpError ? failed(e) : "invalid" });
    }
  };
  manage = async (path: string, method = "DELETE") => {
    const me = this.state.me;
    if (!me) return;
    this.query?.abort();
    try {
      await request(path, me, undefined, undefined, method);
      if (path === "account" || path === "browsers/" + me.browser_id)
        await forget(me);
      const target =
        /^(?:computers|browsers\/[0-9a-f-]+\/grants)\/([0-9a-f-]+)$/.exec(path);
      this.channel?.postMessage(target ? "permissions-changed" : "changed");
      await this.refresh();
    } catch (e) {
      this.update({ status: failed(e) });
    }
  };
  logout = async () => {
    const me = this.state.me;
    if (!me) return;
    this.reset();
    localStorage.setItem(pending, scope(me, me.browser_id ?? ""));
    await forget(me).catch(() => {});
    await this.refresh();
  };
  private release() {
    this.attempt?.abort();
    this.socket?.close();
    this.socket = undefined;
    this.update({
      active: false,
      live: undefined,
      current: undefined,
      status: "ready",
    });
  }
  leaveWorkspace = () => {
    this.release();
    void this.refresh();
  };
  endSession = async (id: string, current: boolean) => {
    const me = this.state.me;
    if (!me) return;
    await request(
      "sessions/" + id,
      me,
      undefined,
      undefined,
      id === "revoke-others" || id === "revoke-all" ? "POST" : "DELETE",
    );
    if (current) {
      this.reset();
      this.channel?.postMessage("session-ended");
    }
    await this.refresh();
  };
  disconnect = () => {
    this.drafts.reset();
    this.release();
    void this.refresh();
  };
  switchComputer = async (route: string) => {
    if (
      !this.state.active ||
      !this.state.devices.some(
        (d) => d.route === route && d.online && !d.paused,
      )
    )
      return;
    this.release();
    await this.refresh();
    const next = this.state.devices.find((d) => d.route === route);
    if (next && this.state.status === "ready" && !this.state.active)
      this.connect(next);
  };
  connect = (pc: Device, preferDirect = false) => {
    const { me, trusted } = this.state;
    if (
      !me?.browser_id ||
      !trusted ||
      pc.allowed === false ||
      !pc.online ||
      pc.paused ||
      !this.state.devices.includes(pc) ||
      this.state.active
    )
      return;
    if (!navigator.locks) {
      this.update({ status: "unsupported" });
      return;
    }
    this.query?.abort();
    const { signal } = (this.attempt = new AbortController());
    this.update({ active: true, status: "contacting", current: pc });
    void exclusively(scope(me, me.browser_id) + pc.id, async () => {
      for (let count = 0; ; count++) {
        signal.throwIfAborted();
        try {
          const start = performance.now();
          const socket = await dial(
            me,
            pc,
            signal,
            preferDirect && pc.rtc === true && count === 0,
          );
          if (signal.aborted) {
            socket.close();
            return;
          }
          this.socket = socket;
          const grant = authorization(await socket.receive(), pc.policy);
          signal.throwIfAborted();
          this.update({ status: "syncing" });
          if (!grant.messages)
            this.drafts.retain(
              new Set(
                this.state.devices
                  .filter((d) => d.route !== pc.route)
                  .map((d) => d.route),
              ),
            );
          const client = new Client(++this.generation, socket);
          const done = client
            .run()
            .catch((e) => (failed(e) === "invalid" ? "invalid" : "closed"));
          client.listen((ev, value) => {
            const live = this.state.live;
            if (live?.client === client && ev === "state")
              this.update({
                live: { ...live, snapshot: value as LinkStateSnapshot },
              });
          });
          const snapshot = await client.snapshot();
          signal.throwIfAborted();
          this.update({
            status:
              grant.messages || grant.review || grant.approvals
                ? "write"
                : "read",
            live: {
              client,
              grant,
              snapshot,
              path: socket.direct
                ? "direct"
                : preferDirect
                  ? "fallback"
                  : "relay",
              setupMs: Math.round(performance.now() - start),
            },
          });
          const result = await done;
          if (result === "invalid") throw new Error("invalid");
          signal.throwIfAborted();
          this.update({ live: undefined, status: "retry" });
          // A locally closed or revoked connection disappears at the authority.
          // A sleeping tab or a network failure revalidates before a new ticket.
          if (result === "disconnected" || count >= 5) throw new HttpError(404);
        } catch (e) {
          signal.throwIfAborted();
          if (failed(e) !== "unavailable" || count >= 5) throw e;
          this.update({ live: undefined, status: "retry" });
        } finally {
          if (!signal.aborted) this.socket?.close();
        }
        while (document.hidden || !navigator.onLine) await wait(500, signal);
        await wait(retryMs(count), signal);
        const next = await request<Me>("me", undefined, undefined, signal);
        const list = await request<Computer[]>(
          "computers",
          undefined,
          undefined,
          signal,
        );
        const target = list.find((item) => item.id === pc.id);
        if (
          !target ||
          target.allowed === false ||
          target.grant !== pc.grant ||
          target.paused ||
          target.policy !== pc.policy
        )
          throw new HttpError(409);
        if (
          next.csrf !== me.csrf ||
          scope(next, next.browser_id ?? "") !== scope(me, me.browser_id ?? "")
        )
          throw new HttpError(403);
      }
    }).catch((e) => {
      if (signal.aborted) return;
      this.update({
        live: undefined,
        active: false,
        current: undefined,
        status: failed(e),
      });
      if (e instanceof HttpError && [401, 403, 404, 409].includes(e.status)) {
        if (e.status === 401 || e.status === 403) this.drafts.reset();
        else
          this.drafts.retain(
            new Set(
              this.state.devices
                .filter((d) => d.route !== pc.route)
                .map((d) => d.route),
            ),
          );
        void this.refresh();
      }
    });
  };
}
