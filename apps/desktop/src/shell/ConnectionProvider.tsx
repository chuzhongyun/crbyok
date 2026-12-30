import {
  createContext,
  useContext,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  useSyncExternalStore,
  type ReactNode,
} from "react";
import { onlineManager, useQueryClient } from "@tanstack/react-query";
import { useMeta } from "../api/meta";
import { instanceKey } from "../api/keys";
import {
  connectionState,
  hasSession,
  historyBlocked,
  retryConnection,
  subscribeConnection,
  type ConnectionState,
} from "../api/session";
import { remember } from "../app/launchSnapshot";
import { mark } from "../app/performance";
import { useMessage } from "../ui/message";

const Connection = createContext<
  | (ConnectionState & {
      retry: () => void;
      secondary: boolean;
      background: boolean;
      onPaint: (id: string) => void;
    })
  | null
>(null);

export function useConnection() {
  const value = useContext(Connection);
  if (!value) throw new Error("Missing ConnectionProvider");
  return value;
}

/** A committed page may release background work after its first paint. */
export function usePageData(name: string, loaded: boolean) {
  const connection = useContext(Connection);
  const { instanceId, kind, background, onPaint } = connection ?? {};
  useEffect(() => {
    if (!loaded) return;
    mark("app.page-data." + name);
    if (name === "calls") mark("app.calls.first-page");
  }, [name, loaded]);
  useEffect(() => {
    if (!loaded || !onPaint || !instanceId || kind !== "ready" || background) return;
    let frame = requestAnimationFrame(() => {
      frame = requestAnimationFrame(() => {
        if (!document.hidden) onPaint(instanceId);
      });
    });
    return () => cancelAnimationFrame(frame);
  }, [loaded, instanceId, kind, background, onPaint]);
}

export function ConnectionProvider({ children }: { children: ReactNode }) {
  const state = useSyncExternalStore(subscribeConnection, connectionState);
  const refetch = useMeta();
  const client = useQueryClient();
  const previous = useRef<ConnectionState>({ kind: "connecting" });
  const started = useRef(false);
  const message = useMessage();
  const { instanceId, kind } = state;
  const blocked = historyBlocked(state.history);
  const [secondary, setSecondary] = useState<string>();
  const [background, setBackground] = useState<string>();

  useLayoutEffect(() => {
    const old = previous.current;
    previous.current = state;
    if (old.instanceId && old.instanceId !== instanceId) {
      const filter = { queryKey: instanceKey(old.instanceId) };
      void client.cancelQueries(filter);
      client.removeQueries(filter);
      if (instanceId) message(t("本地服务已更换，请重新检查配置"));
      setSecondary(undefined);
      setBackground(undefined);
    }
    if (kind !== "ready" || !instanceId) return;
    if (state.history === "lite") remember({ month: undefined });
    onlineManager.setOnline(true);
    if (!started.current) {
      started.current = true;
      mark("app.meta-ready");
      mark("app.ready");
    }
    if (old.instanceId === instanceId && !blocked && (old.kind !== "ready" || historyBlocked(old.history))) {
      void client.invalidateQueries({ queryKey: instanceKey(instanceId) }, { cancelRefetch: false });
    }
  }, [state, client, message, instanceId, kind, blocked]);

  useEffect(() => {
    if (!instanceId || kind !== "ready" || blocked) return;
    setSecondary(instanceId);
    if (background === instanceId) return;
    let timer = 0;
    const schedule = () => {
      clearTimeout(timer);
      if (!document.hidden) timer = window.setTimeout(() => setBackground(instanceId), 2000);
    };
    schedule();
    document.addEventListener("visibilitychange", schedule);
    return () => {
      clearTimeout(timer);
      document.removeEventListener("visibilitychange", schedule);
    };
  }, [instanceId, kind, background, blocked]);

  return (
    <Connection.Provider
      value={{
        ...state,
        onPaint: setBackground,
        retry: () => {
          if (hasSession()) void refetch({ cancelRefetch: false });
          else void retryConnection();
        },
        secondary: !blocked && !!instanceId && secondary === instanceId,
        background: !blocked && !!instanceId && background === instanceId,
      }}
    >
      {children}
    </Connection.Provider>
  );
}
