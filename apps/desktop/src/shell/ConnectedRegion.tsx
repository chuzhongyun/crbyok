import { type ReactNode } from "react";
import { historyBlocked } from "../api/session";
import { ApiScopeProvider } from "../app/ApiScope";
import { useConnection } from "./ConnectionProvider";

export function ConnectedRegion({
  children,
  fallback = null,
  controls = false,
  needsHistory = false,
}: {
  children: ReactNode;
  fallback?: ReactNode;
  controls?: boolean;
  needsHistory?: boolean;
}) {
  const { instanceId, kind, history } = useConnection();
  const blocked = historyBlocked(history);
  if (!instanceId || (blocked && needsHistory)) return fallback;
  return (
    <ApiScopeProvider key={instanceId} instanceId={instanceId}>
      {controls ? (
        <fieldset style={{ display: "contents" }} disabled={kind !== "ready" || blocked}>
          {children}
        </fieldset>
      ) : (
        children
      )}
    </ApiScopeProvider>
  );
}
