import { acceptView } from "@crbyok/remote-ui";
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { mobileBridge, type SessionView } from "../bridge";

let nextSerial = Date.now() * 1000;

export function useActiveSession(
  connectionId: number,
  epoch: number,
  session: string | null,
  available: boolean,
  cached: SessionView | null,
  showError: (msg: string) => void,
) {
  const [foreground, setForeground] = useState(!document.hidden);
  const [retry, setRetry] = useState(0);
  const [failed, setFailed] = useState(false);
  const [snapshot, setSnapshot] = useState<SessionView | null>(null);
  const [older, setOlder] = useState<Pick<SessionView, "items" | "before" | "serial">>();
  const owner = useRef(0);
  const [serial, setSerial] = useState(0);
  const running = available && foreground && !!session;

  useEffect(() => {
    const visibility = () => setForeground(!document.hidden);
    document.addEventListener("visibilitychange", visibility);
    return () => document.removeEventListener("visibilitychange", visibility);
  }, []);

  useLayoutEffect(() => {
    let id = ++nextSerial;
    owner.current = id;
    setSerial(id);
    setFailed(false);
    if (!running || !session) {
      owner.current = 0;
      return;
    }
    let opened = false;
    let recovering = false;
    const active = () => id === owner.current;
    const receive = (view: SessionView) => {
      if (active()) setSnapshot(prev => acceptView(prev, view, connectionId, session, id));
    };
    const open = async (recovery = false): Promise<void> => {
      if (!active() || recovering) return;
      recovering = recovery;
      if (recovery) {
        id = ++nextSerial;
        owner.current = id;
        setSerial(id);
        setSnapshot(null);
        setOlder(undefined);
      }
      const opening = id;
      opened = true;
      try {
        const view = await mobileBridge.sessionAction<SessionView>(connectionId, "open", {
          session,
          epoch,
          serial: id,
          window: 40,
        });
        if (!active() || id !== opening) return;
        if (
          view.session_id !== session ||
          view.serial !== opening ||
          (view.connection_id != null && view.connection_id !== connectionId)
        )
          throw new Error("resync");
        receive(view);
      } catch (error) {
        if (!active() || opening !== id) return;
        if (!recovery && String(error).includes("resync")) return open(true);
        setFailed(true);
        showError(String(error));
      } finally {
        if (opening === id) recovering = false;
      }
    };
    const listeners = Promise.all([
      mobileBridge.listenSession(receive),
      mobileBridge.listenResync((n) => {
        if (n === id) void open(true);
      }),
    ]);
    void listeners
      .then(() => open())
      .catch((e) => {
        if (active()) {
          setFailed(true);
          showError(String(e));
        }
      });
    return () => {
      owner.current = 0;
      void listeners.then((unbind) => unbind.forEach((fn) => fn())).catch(() => {});
      if (opened)
        void mobileBridge.sessionAction(connectionId, "close", { session, serial: id }).catch(() => {});
    };
  }, [connectionId, epoch, session, running, retry, showError]);

  const mine = snapshot?.session_id === session ? snapshot : null;
  const ready =
    running && !failed && mine?.serial === serial && serial === owner.current && mine.hydrated;
  const prefix = older?.serial === serial ? older : undefined;
  const before = prefix?.before ?? mine?.before ?? 0;
  const earlier = useCallback(async () => {
    if (!ready || document.hidden || owner.current !== serial) return;
    try {
      if (!mine?.earlier && before) {
        const page = await mobileBridge.sessionAction<Pick<SessionView, "items" | "before">>(
          connectionId,
          "history",
          { session, serial, before },
        );
        if (owner.current === serial)
          setOlder({ serial, before: page.before, items: [...page.items, ...(prefix?.items ?? [])] });
        return;
      }
      const view = await mobileBridge.sessionAction<SessionView>(connectionId, "earlier", {
        session,
        serial,
        count: 50,
      });
      if (owner.current === serial && view.serial === serial && view.session_id === session) {
        setSnapshot((prev) => (prev && prev.seq > view.seq ? prev : view));
      }
    } catch (e) {
      if (owner.current !== serial) return;
      if (String(e).includes("resync")) setRetry((n) => n + 1);
      else showError(String(e));
    }
  }, [connectionId, ready, serial, session, showError, before, mine?.earlier, prefix]);

  return {
    ready,
    failed,
    serial,
    foreground,
    earlier,
    view: mine
      ? {
          ...mine,
          earlier: mine.earlier || before > 0,
          items: prefix ? [...prefix.items, ...mine.items] : mine.items,
        }
      : cached,
    refresh: () => setRetry((n) => n + 1),
    current: () => ready && !document.hidden && owner.current === serial,
  };
}
