import { useSyncExternalStore } from "react";
import { useQuery } from "@tanstack/react-query";
import { controlApi } from "./client";
import { sessionMetaKey } from "./keys";
import { connectionEpoch, subscribeConnection } from "./session";

/** Backend identity, contract hash, and storage layout. */
export function useMeta() {
  const epoch = useSyncExternalStore(subscribeConnection, connectionEpoch);
  return useQuery({
    queryKey: sessionMetaKey(epoch),
    queryFn: () => controlApi.meta(),
    staleTime: Infinity,
    gcTime: Infinity,
  });
}
