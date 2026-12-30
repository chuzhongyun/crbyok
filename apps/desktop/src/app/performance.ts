/**
 * Frontend performance marks used by the 2.0 shell budgets.
 *
 * Marks are namespaced so a browser profile can separate them from framework
 * marks. `app.bootstrap.start` is recorded in `index.tsx` before React mounts;
 * `app.ready` when the first backend identity is verified; `app.route.<name>` when
 * a lazy route module finishes loading; `app.calls.first-page` when the first
 * page of calls renders.
 */
const PREFIX = "byok:";

export function mark(name: string) {
  if (typeof performance === "undefined") return;
  performance.mark(`${PREFIX}${name}`);
}

export function measure(name: string, start: string, end?: string) {
  if (typeof performance === "undefined") return;
  const startMark = `${PREFIX}${start}`;
  const endMark = `${PREFIX}${end ?? name}`;
  try {
    const entry = performance.measure(`${PREFIX}${name}`, startMark, endMark);
    if (import.meta.env.DEV) {
      console.debug(`[perf] ${name}: ${entry.duration.toFixed(1)} ms`);
    }
  } catch {
    // A mark was dropped (for example a route opened directly); no measurement.
  }
}

/** Marks the end of a named span when the returned callback runs. */
export function span(name: string, start = `${name}.start`): () => void {
  mark(start);
  return () => {
    mark(name);
    measure(name, start);
  };
}

mark("app.bootstrap.start");
