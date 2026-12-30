import { createRoot } from "react-dom/client";
import { TaskPanel } from "../../src/components/TaskPanel";
import type { Live } from "../../src/connection/state";
import type { LinkTask, SessionView } from "@crbyok/remote-ui";

// Deterministic frames for cases which cannot be scheduled through a real shell.
export function mountTask() {
  const host = document.createElement("div");
  document.body.replaceChildren(host);
  const root = createRoot(host);
  const watch: { current?: LinkTask; epoch?: number } = {};
  const calls: { method: string; request: Record<string, unknown> }[] = [];
  const listeners = new Set<(name: string, data: unknown) => void>();
  const live = {
    grant: { messages: true },
    client: {
      id: 1,
      listen(fn: (name: string, data: unknown) => void) {
        listeners.add(fn);
        return () => listeners.delete(fn);
      },
      async request(method: string, request: Record<string, unknown>) {
        calls.push({ method, request });
      },
    },
  } as unknown as Live;
  function render(since: number, epoch = 1) {
    const task = {
      id: "build",
      label: "build",
      since_ms: since,
      shell: true,
      can_stop: true,
      queued: false,
    };
    const view = {
      serial: 7,
      hydrated: true,
      session_id: "chat",
    } as SessionView;
    root.render(
      <TaskPanel
        key={epoch}
        live={live}
        tasks={[task]}
        epoch={epoch}
        view={view}
        watch={watch}
      />,
    );
  }
  function emit(index: number, tail: string, exit?: number) {
    for (const fn of listeners)
      fn("output", {
        ...calls[index].request,
        tail,
        exit,
        finished: exit != null,
      });
  }
  render(10);
  return { render, emit, calls };
}
