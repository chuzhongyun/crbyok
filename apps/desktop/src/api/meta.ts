import { useEffect, useSyncExternalStore } from "react";
import { useQuery } from "@tanstack/react-query";
import { controlApi, ControlRequestError } from "./client";
import { CONTROL_PROTOCOL_VERSION, CONTROL_SCHEMA_HASH } from "./generated";
import { sessionMetaKey } from "./keys";
import { beginWake, connectionEpoch, connectionState, finishProbe, hasSession, retryConnection, subscribeConnection } from "./session";

function transient(error: unknown) {
  return error instanceof TypeError
    || (error instanceof DOMException && error.name === "TimeoutError")
    || (error instanceof ControlRequestError && error.status >= 500);
}

/** One probe per session. Revoke writes on the first failure, before Query retries. */
export function useMeta() {
  const epoch = useSyncExternalStore(subscribeConnection, connectionEpoch);
  const { refetch } = useQuery({
    queryKey: sessionMetaKey(epoch),
    enabled: hasSession(),
    queryFn: async ({ signal }) => {
      if (epoch !== connectionEpoch()) throw new Error("stale session");
      const controller = new AbortController();
      const cancel = () => controller.abort();
      signal.addEventListener("abort", cancel);
      const timeout = window.setTimeout(cancel, 10_000);
      try {
        const meta = await controlApi.meta({ signal: controller.signal });
        if (controller.signal.aborted) throw new DOMException("Local service timeout", "TimeoutError");
        if (meta?.control_protocol_version !== CONTROL_PROTOCOL_VERSION
          || !["ready", "lite", "recovering", "unavailable"].includes(meta.history_state)
          || meta.schema_hash !== CONTROL_SCHEMA_HASH || typeof meta.backend_instance_id !== "string" || !meta.backend_instance_id.trim()) {
          finishProbe(epoch, "mismatch");
        } else {
          finishProbe(epoch, "ready", meta.backend_instance_id, meta.history_state);
        }
        return meta;
      } catch (cause) {
        if (signal.aborted) throw cause;
        const error = controller.signal.aborted ? new DOMException("Local service timeout", "TimeoutError") : cause;
        finishProbe(epoch, transient(error) ? "reconnecting" : "rejected");
        throw error;
      } finally {
        signal.removeEventListener("abort", cancel);
        window.clearTimeout(timeout);
      }
    },
    networkMode: "always",
    staleTime: Infinity,
    retry: (count, error) => count < 2 && transient(error),
    retryDelay: count => 200 * 2 ** count,
    refetchInterval: ({ state }) => transient(state.error) ? 5_000 : state.data?.history_state === "recovering" ? 250 : false,
    refetchOnReconnect: false,
    refetchOnWindowFocus: false,
  });

  useEffect(() => {
    let hidden = document.hidden;
    const probe = (event: Event) => {
      if (document.hidden) { hidden = true; return; }
      if (!hasSession()) {
        if (connectionState().kind !== "failed") void retryConnection();
        return;
      }
      if (connectionState().kind === "mismatch") return;
      if (hidden || (event.type === "pageshow" && (event as PageTransitionEvent).persisted)) beginWake();
      hidden = false;
      void refetch({ cancelRefetch: false });
    };
    window.addEventListener("focus", probe);
    window.addEventListener("online", probe);
    window.addEventListener("pageshow", probe);
    document.addEventListener("visibilitychange", probe);
    return () => {
      window.removeEventListener("focus", probe);
      window.removeEventListener("online", probe);
      window.removeEventListener("pageshow", probe);
      document.removeEventListener("visibilitychange", probe);
    };
  }, [refetch]);
  return refetch;
}
