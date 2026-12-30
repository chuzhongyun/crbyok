import { useEffect, useRef, useState } from "react";
import { mobileBridge, type ActiveConnectionStatus, type PairedComputer } from "../bridge";
import type { Strings } from "../i18n/strings";

function parseRoute(raw: string) {
  try {
    const url = new URL(raw);
    const [, device, sid, ...extra] = url.pathname.split("/");
    if (url.protocol !== "crbyok:" || url.host !== "session" || !device || !sid || extra.length) return;
    return {
      device: decodeURIComponent(device),
      sid: decodeURIComponent(sid),
      interaction: url.searchParams.get("interaction") || undefined,
    };
  } catch {
    return;
  }
}

export function useNotificationRoute(
  computers: PairedComputer[],
  initialized: boolean,
  status: ActiveConnectionStatus,
  reconnecting: boolean,
  preferred: string | null,
  connect: (device: string) => Promise<boolean>,
  show: (sid: string, device: string, interaction?: string) => void,
  strings: Strings,
  error: (message: string) => void,
  confirm: (message: string, signal: AbortSignal) => Promise<boolean>,
) {
  const [pending, setPending] = useState<ReturnType<typeof parseRoute>>();
  const confirmation = useRef<AbortController | null>(null);
  const started = useRef<typeof pending>(undefined);
  const latest = useRef<typeof pending>(undefined);
  useEffect(() => {
    let alive = true;
    const receive = (urls: string[]) => {
      if (!alive) return;
      const next = urls.map(parseRoute).find(Boolean);
      if (!next) return;
      confirmation.current?.abort();
      latest.current = next;
      setPending(next);
    };
    const subscription = mobileBridge.listenUrls(receive);
    void subscription
      .then(async () => {
        const urls = await mobileBridge.launchUrls();
        if (!latest.current && urls) receive(urls);
      })
      .catch((e) => {
        if (alive) error(String(e));
      });
    return () => {
      alive = false;
      confirmation.current?.abort();
      void subscription.then((fn) => fn()).catch(() => {});
    };
  }, [error]);

  useEffect(() => {
    if (!pending || !initialized) return;
    const { device, sid, interaction } = pending;
    const pc = computers.find((c) => c.device_id === device);
    if (!pc) {
      setPending(undefined);
      error(strings.noComputer);
      return;
    }
    if (!status.connected || status.device_id !== device) {
      const current = status.device_id ?? preferred ?? computers[0]?.device_id;
      if (started.current === pending || (reconnecting && current === device)) return;
      started.current = pending;
      const controller = new AbortController();
      confirmation.current = controller;
      void (async () => {
        if (
          current &&
          current !== device &&
          !(await confirm(strings.switchDevice + " · " + pc.name, controller.signal))
        ) {
          if (latest.current === pending) setPending(undefined);
          return;
        }
        if (latest.current === pending && !(await connect(device)) && latest.current === pending)
          setPending(undefined);
      })();
      return;
    }
    const client = status.state?.clients.find((c) => c.id === "cursor");
    if (status.state && !client?.enabled) {
      setPending(undefined);
      error(strings.clientNotExposedHint);
      return;
    }
    if (!client?.ready) return;
    setPending(undefined);
    if (!status.state?.sessions.some((s) => s.session_id === sid && s.client === client.id))
      error(strings.noSession);
    else show(sid, device, interaction);
  }, [
    pending,
    computers,
    initialized,
    status,
    reconnecting,
    preferred,
    connect,
    show,
    error,
    strings,
    confirm,
  ]);
  return (device: string, sid: string) => {
    const route = { device, sid, interaction: undefined };
    confirmation.current?.abort();
    latest.current = route;
    setPending(route);
  };
}
