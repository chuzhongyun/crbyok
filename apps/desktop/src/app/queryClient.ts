import { QueryClient } from "@tanstack/react-query";
import { ControlRequestError } from "../api/client";

/**
 * One query client for backend state.
 *
 * Defaults favor explicit invalidation over polling: the desktop UI mutates
 * through the control API and tells the client which topic changed. Pages
 * that must poll (the live call list) opt in themselves and stop while the
 * window is hidden. `gcTime` bounds how much detached data stays resident.
 */
export const queryClient = new QueryClient({
  defaultOptions: {
    queries: {
      staleTime: 10_000,
      gcTime: 5 * 60_000,
      refetchOnWindowFocus: false,
      refetchOnReconnect: true,
      retry: (failureCount, error) => {
        // A contract error or conflict will not fix itself; only transient
        // transport failures are worth a second attempt.
        if (error instanceof ControlRequestError && error.status < 500) return false;
        return failureCount < 2;
      },
    },
    mutations: {
      networkMode: "always",
      retry: 0,
    },
  },
});
