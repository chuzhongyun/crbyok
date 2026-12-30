// Never pass account IDs, CSRF values or credentials between tabs.
export async function withSessionLock<T>(
  run: () => Promise<T>,
  signal?: AbortSignal,
): Promise<T> {
  if (!navigator.locks) return run();
  return navigator.locks.request("crbyok.web.session", { signal }, run);
}

export function staffEvents(onChange: () => void) {
  const channel =
    typeof BroadcastChannel === "undefined"
      ? null
      : new BroadcastChannel("crbyok.web.staff");
  if (channel) channel.onmessage = onChange;
  const refresh = () => {
    if (!document.hidden) onChange();
  };
  window.addEventListener("focus", refresh);
  window.addEventListener("pageshow", refresh);
  window.addEventListener("online", refresh);
  return () => {
    channel?.close();
    window.removeEventListener("focus", refresh);
    window.removeEventListener("pageshow", refresh);
    window.removeEventListener("online", refresh);
  };
}

export function announceStaffChange() {
  if (typeof BroadcastChannel === "undefined") return;
  const channel = new BroadcastChannel("crbyok.web.staff");
  channel.postMessage("refresh");
  channel.close();
}

// Only the read-only session probe can be retried when the winning tab's
// Set-Cookie has not arrived yet. Never replay an authorization code.
export async function confirmedSession<T>(
  read: () => Promise<T>,
  pending: boolean,
  unauthorized: (e: unknown) => boolean,
) {
  const delays = pending ? [150, 350, 750, 1250] : [];
  for (const ms of delays) {
    try {
      return await read();
    } catch (e) {
      if (!unauthorized(e)) throw e;
      await new Promise((resolve) => setTimeout(resolve, ms));
    }
  }
  return read();
}
