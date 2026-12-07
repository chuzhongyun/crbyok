import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useApiScope } from "../app/ApiScope";
import { controlApi } from "./client";
import type { Overview } from "./generated";
import { apiKeys } from "./keys";

export type OverviewFilter = {
  startMs: number;
  endMs: number;
  modelHashes?: string[];
  bucketMs?: number;
};

/** Zero-valued overview rendered before the first response arrives. */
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

export function useOverview(filter?: OverviewFilter) {
  const scope = useApiScope();
  return useQuery<Overview>({
    queryKey: apiKeys.overview(scope, filter ?? "all"),
    queryFn: ({ signal }) => controlApi.overview(
      filter ? {
        start_ms: filter.startMs,
        end_ms: filter.endMs,
        model_hashes: filter.modelHashes?.length ? JSON.stringify(filter.modelHashes) : null,
        bucket_ms: filter.bucketMs ?? null,
      } : {},
      { signal },
    ),
    staleTime: 10_000,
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
