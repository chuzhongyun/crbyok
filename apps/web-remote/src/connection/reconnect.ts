export function retryMs(attempt: number, jitter = Math.random()) {
  return Math.round(
    (Math.min(30000, 500 * 2 ** Math.min(6, attempt)) * (1 + jitter)) / 2,
  );
}
export function wait(ms: number, signal: AbortSignal): Promise<void> {
  signal.throwIfAborted();
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => {
      signal.removeEventListener("abort", cancel);
      resolve();
    }, ms);
    const cancel = () => {
      clearTimeout(timer);
      reject(signal.reason);
    };
    signal.addEventListener("abort", cancel, { once: true });
  });
}
export async function exclusively(route: string, task: () => Promise<void>) {
  await navigator.locks.request(
    "crbyok-" + route,
    { ifAvailable: true },
    async (lock) => {
      if (!lock) throw new Error("busy");
      await task();
    },
  );
}
