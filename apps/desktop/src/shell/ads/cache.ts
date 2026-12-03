import type { AdSlot } from "./types";

const adCacheStorageKey = "crbyok:ad-runtime";

export function loadCachedAds(): AdSlot[] {
  try {
    const value: unknown = JSON.parse(localStorage.getItem(adCacheStorageKey) ?? "null");
    if (!value || typeof value !== "object" || !Array.isArray((value as { slots?: unknown }).slots)) return [];
    return (value as { slots: AdSlot[] }).slots;
  } catch {
    return [];
  }
}

export function saveCachedAds(slots: AdSlot[]): void {
  try {
    localStorage.setItem(adCacheStorageKey, JSON.stringify({ slots }));
  } catch {
    // The current session still uses the fetched ads when storage is unavailable.
  }
}

export function adContentFingerprint(ad: AdSlot): string {
  const canonical = JSON.stringify({
    kind: ad.kind ?? "promotion",
    target: {
      title: ad.target.title,
      description: ad.target.description,
      imageUrl: ad.target.imageUrl ?? "",
    },
    content: {
      title: ad.content.title,
      description: ad.content.description,
      imageUrl: ad.content.imageUrl ?? "",
      details: ad.content.details ?? [],
      button: ad.content.button ?? null,
    },
  });
  let h1 = 0x811c9dc5;
  let h2 = 0x01000193;
  for (let i = 0; i < canonical.length; i += 1) {
    const ch = canonical.charCodeAt(i);
    h1 = Math.imul(h1 ^ ch, 0x01000193);
    h2 = Math.imul(h2 ^ (ch + i), 0x85ebca6b);
  }
  return `${(h1 >>> 0).toString(16).padStart(8, "0")}${(h2 >>> 0).toString(16).padStart(8, "0")}`;
}
