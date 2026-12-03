import type { Locale } from "../i18n/runtime";
import { controlApi } from "./client";
import type { AdRuntime } from "./generated";

export function fetchPromotions(locale: Locale): Promise<AdRuntime> {
  return controlApi.promotionsList({
    headers: {
      "accept-language": locale,
    },
  });
}

export function dismissPromotion(id: string, reason: string): Promise<void> {
  return controlApi.promotionsDismiss(id, { reason });
}
