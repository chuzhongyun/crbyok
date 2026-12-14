import { useQuery } from "@tanstack/react-query";
import { useApiScope } from "../app/ApiScope";
import type { Locale } from "../i18n/runtime";
import { controlApi } from "./client";
import type { AboutConfigResponse } from "./generated";
import { apiKeys } from "./keys";

const ABOUT_STALE_TIME_MS = 10 * 60 * 1_000;

export function useAboutConfig(locale: Locale, enabled = true) {
  const scope = useApiScope();
  return useQuery<AboutConfigResponse | null>({
    queryKey: apiKeys.about(scope, locale),
    queryFn: () =>
      controlApi.aboutGet({
        headers: {
          "accept-language": locale,
        },
      }),
    enabled,
    staleTime: ABOUT_STALE_TIME_MS,
    retry: false,
  });
}
