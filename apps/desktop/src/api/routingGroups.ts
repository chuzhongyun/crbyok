import { useQuery } from "@tanstack/react-query";
import { useApiScope } from "../app/ApiScope";
import { controlApi } from "./client";
import type { RouteEntry } from "./generated";
import { topicKey } from "./keys";

export function useRoutingGroups() {
  const scope = useApiScope();
  return useQuery({
    queryKey: [...topicKey(scope, "models"), "routing-groups"],
    queryFn: () => controlApi.routingGroupsList(),
  });
}

export function useRouteOptions(entry: RouteEntry) {
  const { data } = useRoutingGroups();
  return (data?.items ?? []).filter(g => g.id && g.enabled && g.entries.includes(entry))
    .map(g => ({ value: g.id!, group: t("路由组"), label: g.name + " · group/" + g.slug }));
}
