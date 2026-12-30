import { type ReactNode } from "react";
import { beforeEach } from "vitest";
import { connectionEpoch, finishProbe } from "../../src/api/session";
import { ApiScopeProvider } from "../../src/app/ApiScope";

/** Feature fixtures render below the real app's already verified boundary. */
export function verifyTestInstance(instanceId: string) {
  beforeEach(() => finishProbe(connectionEpoch(), "ready", instanceId));
  return function VerifiedScope({ children }: { children: ReactNode }) {
    return <ApiScopeProvider instanceId={instanceId}>{children}</ApiScopeProvider>;
  };
}
