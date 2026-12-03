import { createContext, useContext, type ReactNode } from "react";

/**
 * Identity of the backend instance the UI is talking to.
 *
 * Query keys carry it, so a restarted backend cannot serve cached records
 * from the previous instance and an invalidation only clears the current one.
 */
const ApiScopeContext = createContext<string | null>(null);

export function ApiScopeProvider({ instanceId, children }: { instanceId: string; children: ReactNode }) {
  return <ApiScopeContext.Provider value={instanceId}>{children}</ApiScopeContext.Provider>;
}

export function useApiScope(): string {
  const instanceId = useContext(ApiScopeContext);
  if (!instanceId) throw new Error("useApiScope must be used inside ApiScopeProvider");
  return instanceId;
}
