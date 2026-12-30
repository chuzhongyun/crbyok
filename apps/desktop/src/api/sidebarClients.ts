import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useApiScope } from "../app/ApiScope";
import { controlApi } from "./client";
import type { SidebarClientItem } from "./generated";
import { connectionEpoch, connectionState } from "./session";
import { apiKeys } from "./keys";

export function useSidebarClients(enabled = true) {
  const scope = useApiScope();
  return useQuery({
    enabled,
    queryKey: apiKeys.settings(scope, "sidebar-clients"),
    queryFn: ({ signal }) => controlApi.settingsSidebarClientsGet({ signal }),
    retry: false,
    refetchOnWindowFocus: "always",
  });
}

export function useSaveSidebarClients() {
  const cache = useQueryClient();
  const scope = useApiScope();
  const key = apiKeys.settings(scope, "sidebar-clients");
  return useMutation({
    networkMode: "always",
    mutationFn: async (items: SidebarClientItem[]) => {
      const epoch = connectionEpoch();
      try {
        return await controlApi.settingsSidebarClientsUpdate({ items });
      } catch (error) {
        // A disconnected response can still mean the server committed the write.
        if (epoch !== connectionEpoch() || connectionState().instanceId !== scope) throw error;
        const saved = await controlApi.settingsSidebarClientsGet().catch(() => undefined);
        if (saved && !saved.pending && sameLayout(items, saved.items)) return saved;
        throw error;
      }
    },
    onSuccess: async (saved) => {
      await cache.cancelQueries({ queryKey: key });
      cache.setQueryData(key, saved);
    },
  });
}

export function sameLayout(a: SidebarClientItem[], b: SidebarClientItem[]) {
  return (
    a.length === b.length &&
    a.every(({ client, visible }, i) => client === b[i].client && visible === b[i].visible)
  );
}
