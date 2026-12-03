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

export type ConnectionState =
  | { kind: "connecting" }
  | { kind: "ready" }
  | { kind: "failed"; message: string };

const READY_EVENT = "byok://backend-ready";
const FAILED_EVENT = "byok://backend-failed";

const desktop = isTauri();
const listeners = new Set<() => void>();
let state: ConnectionState = { kind: "connecting" };
let session: ControlSession | null = null;
let waiting: Promise<ControlSession> | null = null;
let refreshing: Promise<string> | null = null;
/// Bumped whenever a different backend session becomes active, so the cached
/// `/meta` of a previous backend process cannot satisfy the gate after a
/// restart.
let epoch = 0;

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

function setState(next: ConnectionState) {
  if (
    state.kind === next.kind &&
    (next.kind !== "failed" || (state.kind === "failed" && state.message === next.message))
  ) {
    return;
  }
  state = next;
  listeners.forEach((listener) => listener());
}

function apply(status: BackendStatus) {
  if (status.status === "ready") {
    const next = { baseUrl: status.baseUrl, token: status.controlToken };
    const changed = !session || session.baseUrl !== next.baseUrl || session.token !== next.token;
    if (changed) epoch += 1;
    session = next;
    setState({ kind: "ready" });
    // A replacement session can arrive while the state is already `ready`
    // (for example a backend restart that emits a new ready event). Cached
    // queries keyed by the epoch must still be notified.
    if (changed) listeners.forEach((listener) => listener());
  } else if (status.status === "failed") {
    waiting = null;
    setState({ kind: "failed", message: status.message });
  }
}

if (desktop) {
  // The backend may have started before this module ran, so ask once and let
  // the events report only what happens after that.
  void listen<BackendStatus>(READY_EVENT, (event) => apply(event.payload));
  void listen<BackendStatus>(FAILED_EVENT, (event) => apply(event.payload));
  void invoke<BackendStatus>("backend_status").then(apply).catch(() => {});
} else {
  session = { baseUrl: window.location.origin, token: browserControlToken };
  state = { kind: "ready" };
}

/** Resolves with the address of the control API, waiting for it to start. */
export function controlSession(): Promise<ControlSession> {
  if (session) return Promise.resolve(session);
  waiting ??= new Promise<ControlSession>((resolve, reject) => {
    const settle = () => {
      if (session) {
        listeners.delete(settle);
        resolve(session);
      } else if (state.kind === "failed") {
        listeners.delete(settle);
        waiting = null;
        reject(new Error(state.message));
      }
    };
    listeners.add(settle);
  });
  return waiting;
}

/**
 * Asks the desktop shell for a replacement session token.
 *
 * Session tokens expire, so a long-running window refreshes one through the
 * transport instead of restarting the backend. Browser development has no
 * shell to ask; there the token from the launch URL is all there is.
 */
export function refreshControlSession(): Promise<string> {
  if (!desktop) {
    return Promise.reject(new Error("no desktop shell to refresh the control session"));
  }
  refreshing ??= invoke<string>("refresh_control_session")
    .then((token) => {
      if (session) session = { ...session, token };
      return token;
    })
    .finally(() => {
      refreshing = null;
    });
  return refreshing;
}

export function subscribeConnection(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function connectionState(): ConnectionState {
  return state;
}

/**
 * Identity of the current backend session.
 *
 * `/meta` is keyed by this value: a restarted backend gets a new epoch, so the
 * gate refetches its instance ID instead of accepting the cached meta of the
 * process that just stopped.
 */
export function connectionEpoch(): number {
  return epoch;
}

/** Asks the desktop shell to start the embedded backend again after a failure. */
export async function retryConnection(): Promise<void> {
  if (!desktop) return;
  waiting = null;
  session = null;
  setState({ kind: "connecting" });
  await invoke("retry_backend");
}
