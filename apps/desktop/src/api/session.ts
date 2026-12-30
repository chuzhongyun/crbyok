import { invoke, isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

/**
 * Where the control API lives, and the token that authenticates against it.
 *
 * The desktop window loads the packaged app origin and reaches the embedded
 * backend over `http://127.0.0.1:<port>`, so the address only exists once the
 * backend has bound its listener. The token is minted per WebView, handed over
 * through a Tauri command/event, and lives only in this module for the
 * lifetime of the window. It is never written to disk or to `localStorage`.
 */
export type ControlSession = {
  baseUrl: string;
  token: string;
};

type BackendStatus =
  | { status: "starting" }
  | { status: "ready"; baseUrl: string; controlToken: string }
  | { status: "failed"; message: string };

export type ConnectionState = {
  kind: "connecting" | "verifying" | "ready" | "reconnecting" | "failed" | "unavailable" | "rejected" | "mismatch";
  instanceId?: string;
  history?: string;
};

const desktop = isTauri();
const listeners = new Set<() => void>();
let state: ConnectionState = { kind: "connecting" };
let session: ControlSession | null = null;
let refreshing: Promise<string> | null = null;
let epoch = 0;
let revision = 0;
let waking = false;

// Consume the browser bootstrap fragment before HashRouter sees it. This path
// exists for `vite dev` only; the token stays in memory for the tab.
const browserControlToken = consumeBrowserControlToken();

function consumeBrowserControlToken(): string {
  const fragment = window.location.hash.slice(1);
  const queryAt = fragment.startsWith("/") ? fragment.indexOf("?") : -1;
  const route = queryAt >= 0 ? fragment.slice(0, queryAt) : "";
  const fields = (queryAt >= 0 ? fragment.slice(queryAt + 1) : fragment).split("&");
  let token = "";
  const remaining = fields.filter((field) => {
    const params = new URLSearchParams(field);
    if (!params.has("token")) return true;
    token = params.get("token")?.trim() ?? "";
    return false;
  });
  if (queryAt >= 0 || token) {
    const rest = remaining.join("&");
    const hash = route ? `${route}${rest ? `?${rest}` : ""}` : rest;
    window.history.replaceState(
      window.history.state,
      "",
      `${window.location.pathname}${window.location.search}${hash ? `#${hash}` : ""}`,
    );
  }
  return token;
}

export function historyBlocked(history?: string) {
  return history === "recovering" || history === "unavailable";
}

function publish(kind: ConnectionState["kind"], instanceId?: string, history?: string) {
  state = { kind, instanceId, history };
  listeners.forEach(listener => listener());
}

function apply(status: BackendStatus) {
  revision++;
  if (status.status === "ready" && session?.baseUrl === status.baseUrl && session.token === status.controlToken) return;
  epoch++;
  refreshing = null;
  waking = false;
  if (status.status === "ready") {
    session = { baseUrl: status.baseUrl, token: status.controlToken };
    publish("verifying", state.instanceId);
  } else {
    session = null;
    publish(status.status === "failed" ? "failed" : "connecting");
  }
}

async function readStatus(restart = false) {
  const current = ++revision;
  try {
    if (restart) await invoke("retry_backend");
    const status = await invoke<BackendStatus>("backend_status");
    if (current === revision) apply(status);
  } catch {
    if (current === revision) publish("unavailable");
  }
}

if (desktop) {
  const receive = (event: { payload: BackendStatus }) => apply(event.payload);
  // Register before taking the snapshot. An event supersedes a pending snapshot.
  const initial = revision;
  void Promise.allSettled([
    listen<BackendStatus>("byok://backend-ready", receive),
    listen<BackendStatus>("byok://backend-failed", receive),
  ]).then(() => { if (initial === revision) void readStatus(); });
} else {
  session = { baseUrl: window.location.origin, token: browserControlToken };
  state = { kind: "verifying" };
}

export function subscribeConnection(listener: () => void) {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

export const connectionState = () => state;
export const connectionEpoch = () => epoch;
export const hasSession = () => session !== null;

export function beginWake() {
  waking = true;
}

export function finishProbe(generation: number, result: "reconnecting" | "rejected" | "mismatch" | "ready", id?: string, history?: string) {
  if (generation !== epoch || !session) return;
  // A replacement session may still point at another backend. Do not reveal
  // the previous scope until its identity has been confirmed.
  if (state.kind === "verifying" && state.instanceId && result === "reconnecting") return;
  waking = false;
  if (result === "ready" && !id?.trim()) result = "mismatch";
  const instance = result === "reconnecting" ? state.instanceId : result === "ready" ? id : undefined;
  if (result === "reconnecting") history = state.history;
  if (state.kind !== result || state.instanceId !== instance || state.history !== history)
    publish(result, instance, history);
}

// Never queue an operation until some future backend becomes available.
export function assertSession(generation: number, probe = false, write = false) {
  if (!session || generation !== epoch || (!probe && (state.kind !== "ready" || (write && (waking || historyBlocked(state.history)))))) {
    throw new Error(t("本地服务暂不可用，请稍后重试"));
  }
}

export function controlSession(): ControlSession {
  if (!session) throw new Error(t("本地服务暂不可用，请稍后重试"));
  return session;
}

export async function refreshControlSession(generation: number, expired: string): Promise<string> {
  assertSession(generation, true);
  const current = controlSession();
  if (current.token !== expired) return current.token;
  if (!desktop) throw new Error("no desktop session");
  refreshing ??= invoke<string>("refresh_control_session").then(token => {
    assertSession(generation, true);
    session = { ...current, token };
    return token;
  }).finally(() => {
    if (generation === epoch) refreshing = null;
  });
  return refreshing;
}

let retrying: Promise<void> | null = null;
export function retryConnection() {
  if (!desktop || session) return;
  if (retrying) return retrying;
  const restart = state.kind === "failed";
  publish("connecting");
  retrying = readStatus(restart).finally(() => { retrying = null; });
  return retrying;
}
