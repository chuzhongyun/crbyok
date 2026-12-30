import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useApiScope } from "../app/ApiScope";
import { controlApi } from "./client";
import type { Overview } from "./generated";
import { apiKeys } from "./keys";

export type OverviewFilter = {
  preset?: string;
  startMs: number;
  endMs: number;
  modelHashes?: string[];
  bucketMs?: number;
  clientActivity?: boolean;
};

/** Shape for calculations only. The page waits for real data before rendering metrics. */
export const EMPTY_OVERVIEW: Overview = {
  metrics: {
    llm_calls: 0,
    successful_calls: 0,
    failed_calls: 0,
    token_usage: 0,
    prompt_tokens: 0,
    input_tokens: 0,
    cache_read_tokens: 0,
    cache_write_tokens: 0,
    output_tokens: 0,
  },
  token_usage_granularity: "day",
  token_usage_series: [],
  observed_models: [],
};

export function useOverview(filter?: OverviewFilter, enabled = true, calendar = false) {
  const scope = useApiScope();
  return useQuery<Overview>({
    enabled,
    queryKey: apiKeys.overview(scope, calendar ? "calendar" : filter ?? "all"),
    queryFn: ({ signal }) => controlApi.overview(
      calendar ? { calendar_only: true } : filter ? {
        start_ms: filter.startMs,
        end_ms: filter.endMs,
        model_hashes: filter.modelHashes?.length ? JSON.stringify(filter.modelHashes) : null,
        bucket_ms: filter.bucketMs ?? null,
        client_activity: filter.clientActivity,
      } : {},
      { signal },
    ),
    placeholderData: (previous, query) => {
      const old = query?.queryKey.at(-1) as OverviewFilter | undefined;
      if (filter?.preset && filter.preset !== "custom" && old?.preset === filter.preset
        && JSON.stringify(old.modelHashes) === JSON.stringify(filter.modelHashes)) return previous;
    },
    staleTime: calendar ? 60_000 : 10_000,
    refetchOnWindowFocus: calendar || !filter || filter.preset === "custom",
  });
}

/** Invalidates every cached topic for the current backend instance. */
export function useRefreshAll() {
  const scope = useApiScope();
  const client = useQueryClient();
  return async () => {
    const refreshHarness = controlApi
      .harnessCursorStatus({ headers: { "cache-control": "no-cache" } })
      .then((status) => {
        client.setQueryData(apiKeys.harness(scope), status);
      })
      .catch(() => client.invalidateQueries({ queryKey: ["byok", scope, "harness"] }));
    await Promise.all([
      refreshHarness,
      ...(["models", "calls", "plugins", "settings", "storage"] as const).map((topic) =>
        client.invalidateQueries({ queryKey: ["byok", scope, topic] }),
      ),
    ]);
  };
}
