import type { HarnessClient } from "../../api/generated";
import { ALL_HARNESS_CLIENTS } from "../harnessClients";
export function normalizeHarnessClients(clients: readonly HarnessClient[] | null | undefined): HarnessClient[] {
  if (!clients) return [...ALL_HARNESS_CLIENTS];
  return ALL_HARNESS_CLIENTS.filter((client) => clients.includes(client));
}

export function effectiveModelClients(
  providerClients: readonly HarnessClient[] | null | undefined,
  modelOverride: readonly HarnessClient[] | null | undefined,
): HarnessClient[] {
  const parent = normalizeHarnessClients(providerClients);
  if (modelOverride == null) return parent;
  return parent.filter((client) => modelOverride.includes(client));
}
