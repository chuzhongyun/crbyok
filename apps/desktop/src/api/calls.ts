import { useInfiniteQuery, useQuery } from "@tanstack/react-query";
import { useApiScope } from "../app/ApiScope";
import { controlApi } from "./client";
import { MAX_PAGE_SIZE, type CallRequest, type CallResponse, type CallSummary, type CursorTraceDetail } from "./generated";
import { apiKeys, type CallListFilters } from "./keys";

// One request keeps the list at the same depth the v1 endpoint returned; the
// keyset cursor is still honoured so Stage 6 can page through a virtualized
// list without changing the contract.
const PAGE_SIZE = MAX_PAGE_SIZE;
const MAX_CACHED_PAGES = 10;
const LIVE_REFRESH_MS = 2_000;

/**
 * Keyset-paginated call list.
 *
 * The query polls only while the calls route is mounted and the window is
 * visible; a background window keeps the pages it already has.
 */
export function useCalls(filters: CallListFilters) {
  const scope = useApiScope();
  return useInfiniteQuery({
    queryKey: apiKeys.calls(scope, filters),
    queryFn: ({ pageParam, signal }) =>
      controlApi.callsList(
        {
          limit: PAGE_SIZE,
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
    refetchInterval: () => (document.visibilityState === "visible" ? LIVE_REFRESH_MS : false),
    refetchIntervalInBackground: false,
  });
}

export function useCallSummary(callId: string) {
  const scope = useApiScope();
  return useQuery<CallSummary>({
    queryKey: apiKeys.call(scope, callId),
    queryFn: () => controlApi.callsDetail(callId),
    enabled: callId.length > 0,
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
