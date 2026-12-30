import { useEffect, useState } from "react";
import type { LinkImageAttachment } from "../bridge";

const images = new Map<string, (LinkImageAttachment & { id: string; previewUrl: string })[]>();
export function draftKey(device: string, client: string, session: string) {
  return `crbyok.draft.${device}.${client}.${session}`;
}

export function forgetDrafts(device: string) {
  const prefix = `crbyok.draft.${device}.`;
  for (const key of Object.keys(localStorage)) {
    if (key.startsWith(prefix)) localStorage.removeItem(key);
  }
  for (const key of images.keys()) if (key.startsWith(prefix)) images.delete(key);
}

export function useDraft(key: string) {
  const [draft, setDraft] = useState(() => localStorage.getItem(key) ?? "");
  useEffect(() => {
    if (draft) localStorage.setItem(key, draft);
    else localStorage.removeItem(key);
  }, [draft, key]);
  return { draft, setDraft };
}

export const draftImages = images;
