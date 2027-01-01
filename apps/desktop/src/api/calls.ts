import { useEffect } from "react";
import { useInfiniteQuery, useQuery, useQueryClient } from "@tanstack/react-query";
import { useApiScope } from "../app/ApiScope";
import { controlApi } from "./client";
import {
  MAX_PAGE_SIZE,
  type CallRequest,
  type CallResponse,
  type CallSummary,
  type CursorTraceDetail,
} from "./generated";
import { apiKeys, type CallListFilters } from "./keys";

const PAGE_SIZE = MAX_PAGE_SIZE;
const MAX_CACHED_PAGES = 10;
const LIVE_REFRESH_MS = 2_000;

/**
 * Keyset-paginated call list.
 *
 * The query polls only while the calls route is mounted and the window is
 * visible; a background window keeps the pages it already has.
 */
export function useCalls(filters: CallListFilters, paused: boolean) {
  const scope = useApiScope();
  const client = useQueryClient();
  const queryKey = apiKeys.calls(scope, filters);
  const history = useInfiniteQuery({
    queryKey,
    queryFn: ({ pageParam, signal }) =>
      controlApi.callsList(
        {
          limit: filters.group_by === "session" ? 12 : PAGE_SIZE,
          group_by: filters.group_by,
          client: filters.client,
          cursor: pageParam,
          model_hash: filters.model_hash || null,
          status: filters.status || null,
          from_ms: filters.from_ms ?? null,
          to_ms: filters.to_ms ?? null,
        },
        { signal },
      ),
    initialPageParam: null as string | null,
    getNextPageParam: (page) => page.next_cursor ?? undefined,
    maxPages: MAX_CACHED_PAGES,
    refetchInterval: (query) =>
      !paused &&
      query.state.data?.pages.length === 1 &&
      query.state.data.pages[0].items.some((c) => c.status === "running")
        ? LIVE_REFRESH_MS
        : false,
    refetchOnMount: false,
    refetchIntervalInBackground: false,
  });
  // Poll only the head while reading history. Refetching every cursor would
  // move the row being read and multiply the request rate by the page count.
  const pages = history.data?.pages;
  const reading = paused || (pages?.length ?? 0) > 1 || Boolean(history.data?.pageParams[0]);
  const head = useQuery({
    queryKey: [...queryKey, "head"],
    queryFn: ({ signal }) => controlApi.callsList({ ...filters, group_by: "attempt", limit: 1 }, { signal }),
    enabled: !!pages,
    refetchOnMount: "always",
    refetchInterval: LIVE_REFRESH_MS,
    refetchIntervalInBackground: false,
  });
  const latest = head.data?.items[0];
  const first = pages?.[0]?.items[0];
  const changed =
    !!latest && (!first || (latest.call_id !== first.call_id && latest.created_at_ms >= first.created_at_ms));
  const { refetch } = history;
  useEffect(() => {
    if (!reading && changed && head.dataUpdatedAt > history.dataUpdatedAt && !history.isFetching) void refetch();
  }, [reading, changed, head.dataUpdatedAt, history.dataUpdatedAt, history.isFetching, refetch]);
  return {
    ...history,
    hasNew: reading && changed,
    restart: () => client.resetQueries({ queryKey, exact: true }),
  };
}

export function useCallSummary(callId: string) {
  const scope = useApiScope();
  return useQuery<CallSummary>({
    queryKey: apiKeys.call(scope, callId),
    queryFn: () => controlApi.callsDetail(callId),
    enabled: callId.length > 0,
    refetchInterval: ({ state }) =>
      state.data?.agent_details && state.data.status === "running" ? LIVE_REFRESH_MS : false,
  });
}

export function useCallRequest(callId: string) {
  const scope = useApiScope();
  return useQuery<CallRequest | null>({
    queryKey: apiKeys.callRequest(scope, callId),
    queryFn: () => controlApi.callsRequest(callId),
    enabled: callId.length > 0,
    // Request bodies are immutable once recorded.
    staleTime: Infinity,
  });
}

const RESPONSE_CHUNK_PAGE_SIZE = 100;

/** Loads recorded response chunks in bounded slices rather than concatenating everything at once. */
export function useCallResponse(callId: string) {
  const scope = useApiScope();
  return useInfiniteQuery<CallResponse>({
    queryKey: apiKeys.callResponse(scope, callId),
    queryFn: ({ pageParam, signal }) =>
      controlApi.callsResponse(
        callId,
        { offset: typeof pageParam === "number" ? pageParam : 0, limit: RESPONSE_CHUNK_PAGE_SIZE },
        { signal },
      ),
    initialPageParam: 0,
    getNextPageParam: (lastPage, allPages) => {
      if (!lastPage.has_more) return undefined;
      return allPages.reduce((sum, page) => sum + page.chunks.length, 0);
    },
    enabled: callId.length > 0,
    staleTime: Infinity,
  });
}

export function useCallTrace(callId: string) {
  const scope = useApiScope();
  return useQuery<CursorTraceDetail | null>({
    queryKey: apiKeys.callTrace(scope, callId),
    queryFn: () => controlApi.callsTrace(callId),
    enabled: callId.length > 0,
    staleTime: Infinity,
  });
}
