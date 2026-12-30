import { useCallback, useEffect, useMemo, useState } from "react";
import { openExternalUrl } from "../../api/client";
import { dismissPromotion, fetchPromotions } from "../../api/promotions";
import type { Locale } from "../../i18n/runtime";
import { NoticeActionType, type AnnouncementItem, type NoticeAction, type NoticesRuntime, type PromotionItem, type SidebarNotice } from "./types";

const emptyRuntime: NoticesRuntime = { announcements: [], promotions: [] };

function cacheKey(locale: Locale): string {
  return `crbyok:notices-runtime:v2:${locale}`;
}

function readRuntime(locale: Locale): NoticesRuntime {
  const cached = readJson<Partial<NoticesRuntime>>(cacheKey(locale), emptyRuntime);
  return {
    announcements: Array.isArray(cached.announcements) ? cached.announcements : [],
    promotions: Array.isArray(cached.promotions) ? cached.promotions : [],
  };
}

export function isAnnouncementActive(item: AnnouncementItem, now: number): boolean {
  if (item.startsAt) {
    const startsAt = Date.parse(item.startsAt);
    if (!Number.isFinite(startsAt) || now < startsAt) return false;
  }
  if (item.expiresAt) {
    const expiresAt = Date.parse(item.expiresAt);
    if (!Number.isFinite(expiresAt) || now >= expiresAt) return false;
  }
  return true;
}

export function noticeKey(kind: "announcement" | "promotion", id: string): string {
  return `${kind === "announcement" ? "a" : "p"}:${id}`;
}

export function noticeFingerprint(notice: SidebarNotice): string {
  const { kind, item } = notice;
  const canonical = JSON.stringify([
    kind,
    kind === "announcement" ? (item.display ?? "card") : "card",
    kind === "announcement" ? item.version : "",
    kind === "announcement" ? item.startsAt ?? "" : "",
    kind === "announcement" ? item.expiresAt ?? "" : "",
    item.target.title,
    item.target.description,
    item.target.imageUrl ?? "",
    item.content.title,
    item.content.description,
    item.content.imageUrl ?? "",
    item.content.details ?? [],
    item.content.buttons ?? [],
  ]);
  let h1 = 0x811c9dc5;
  let h2 = 0x01000193;
  for (let i = 0; i < canonical.length; i += 1) {
    const ch = canonical.charCodeAt(i);
    h1 = Math.imul(h1 ^ ch, 0x01000193);
    h2 = Math.imul(h2 ^ (ch + i), 0x85ebca6b);
  }
  return `${(h1 >>> 0).toString(16).padStart(8, "0")}${(h2 >>> 0).toString(16).padStart(8, "0")}`;
}

function readJson<T>(key: string, fallback: T): T {
  try {
    return (JSON.parse(localStorage.getItem(key) ?? "null") as T) ?? fallback;
  } catch {
    return fallback;
  }
}

function writeJson(key: string, value: unknown): void {
  try {
    localStorage.setItem(key, JSON.stringify(value));
  } catch {
    // Keep in-memory state when storage is unavailable.
  }
}

function useFingerprintMap(storageKey: string) {
  const [map, setMap] = useState<Record<string, string>>(() => {
    const raw = readJson<unknown>(storageKey, {});
    if (!raw || typeof raw !== "object" || Array.isArray(raw)) return {};
    const out: Record<string, string> = {};
    for (const [k, v] of Object.entries(raw as Record<string, unknown>)) {
      if (typeof v === "string" && v) out[k] = v;
    }
    return out;
  });
  const record = useCallback((id: string, fp: string) => {
    setMap((cur) => {
      if (cur[id] === fp) return cur;
      const next = { ...cur, [id]: fp };
      writeJson(storageKey, next);
      return next;
    });
  }, [storageKey]);
  return [map, record] as const;
}

const byPriority = <T extends { priority?: number }>(a: T, b: T) => (b.priority ?? 0) - (a.priority ?? 0);

export function useNoticesState({
  locale,
  enabled = true,
  modalBlocked,
  onActionError,
}: {
  locale: Locale;
  enabled?: boolean;
  modalBlocked: boolean;
  onActionError: (message: string) => void;
}) {
  const [runtime, setRuntime] = useState<NoticesRuntime>(() => readRuntime(locale));
  const [now, setNow] = useState(() => Date.now());
  const [activeCard, setActiveCard] = useState<SidebarNotice | null>(null);
  const [dismissCandidate, setDismissCandidate] = useState<SidebarNotice | null>(null);
  const [dismissReason, setDismissReason] = useState("");
  const [readMap, recordRead] = useFingerprintMap("crbyok:read-notice-fingerprints");
  const [dismissedMap, recordDismissed] = useFingerprintMap("crbyok:dismissed-notice-fingerprints");
  const [ackModalMap, recordAckModal] = useFingerprintMap("crbyok:ack-modal-fingerprints");

  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), 30_000);
    return () => window.clearInterval(timer);
  }, []);

  useEffect(() => {
    if (!enabled) return;
    let disposed = false;
    let pending = false;
    let lastAt = 0;
    setRuntime(readRuntime(locale));
    setActiveCard(null);
    const refresh = () => {
      const now = Date.now();
      if (document.hidden || pending || now - lastAt < 10_000) return;
      pending = true;
      lastAt = now;
      void fetchPromotions(locale)
        .then((fetched) => {
          const next = fetched as unknown as NoticesRuntime;
          if (disposed) return;
          writeJson(cacheKey(locale), next);
          setRuntime(next);
          setActiveCard((cur) => {
            if (!cur) return null;
            const list = cur.kind === "announcement" ? next.announcements : next.promotions;
            const found = list.find((item) => item.id === cur.item.id);
            return found ? ({ kind: cur.kind, item: found } as SidebarNotice) : null;
          });
        })
        .catch(() => {})
        .finally(() => { pending = false; });
    };
    const onVisible = () => { if (document.visibilityState === "visible") refresh(); };
    refresh();
    window.addEventListener("focus", refresh);
    document.addEventListener("visibilitychange", onVisible);
    const timer = window.setInterval(refresh, 60_000);
    return () => {
      disposed = true;
      window.clearInterval(timer);
      window.removeEventListener("focus", refresh);
      document.removeEventListener("visibilitychange", onVisible);
    };
  }, [locale, enabled]);

  const sidebarAnnouncements = useMemo<AnnouncementItem[]>(() => runtime.announcements
    .filter((item) => item.enabled
      && isAnnouncementActive(item, now)
      && ((item.display ?? "card") === "card" || Boolean(item.keepInSidebar))
      && (item.dismissible === false || dismissedMap[noticeKey("announcement", item.id)] !== noticeFingerprint({ kind: "announcement", item })))
    .sort(byPriority), [runtime.announcements, dismissedMap, now]);

  const sidebarPromotions = useMemo<PromotionItem[]>(() => runtime.promotions
    .filter((item) => item.enabled
      && item.placement === "menu"
      && (item.dismissible === false || dismissedMap[noticeKey("promotion", item.id)] !== noticeFingerprint({ kind: "promotion", item })))
    .sort(byPriority), [runtime.promotions, dismissedMap]);

  const activeModal = useMemo<AnnouncementItem | null>(() => {
    if (modalBlocked) return null;
    return runtime.announcements
      .filter((item) => {
        if (!item.enabled || item.display !== "modal" || !isAnnouncementActive(item, now)) return false;
        const key = noticeKey("announcement", item.id);
        const fp = noticeFingerprint({ kind: "announcement", item });
        return ackModalMap[key] !== fp && (item.dismissible === false || dismissedMap[key] !== fp);
      })
      .sort(byPriority)[0] ?? null;
  }, [modalBlocked, runtime.announcements, ackModalMap, dismissedMap, now]);

  const visibleActiveCard = activeCard?.kind === "announcement"
    && !isAnnouncementActive(activeCard.item, now)
    ? null
    : activeCard;

  const openCard = useCallback((notice: SidebarNotice) => {
    recordRead(noticeKey(notice.kind, notice.item.id), noticeFingerprint(notice));
    setActiveCard((cur) => (cur?.kind === notice.kind && cur.item.id === notice.item.id ? null : notice));
  }, [recordRead]);

  const closeCard = useCallback(() => setActiveCard(null), []);

  const acknowledgeModal = useCallback((item: AnnouncementItem) => {
    const key = noticeKey("announcement", item.id);
    const fp = noticeFingerprint({ kind: "announcement", item });
    recordRead(key, fp);
    recordAckModal(key, fp);
  }, [recordRead, recordAckModal]);

  const dismissModalPermanently = useCallback((item: AnnouncementItem) => {
    if (item.dismissible === false) return;
    acknowledgeModal(item);
    recordDismissed(noticeKey("announcement", item.id), noticeFingerprint({ kind: "announcement", item }));
  }, [acknowledgeModal, recordDismissed]);

  const openDismiss = useCallback((notice: SidebarNotice) => {
    if (notice.item.dismissible === false) return;
    setDismissReason("");
    setDismissCandidate(notice);
  }, []);

  const closeDismiss = useCallback(() => {
    setDismissCandidate(null);
    setDismissReason("");
  }, []);

  const confirmDismiss = useCallback(() => {
    if (!dismissCandidate || dismissCandidate.item.dismissible === false) return;
    const key = noticeKey(dismissCandidate.kind, dismissCandidate.item.id);
    const fp = noticeFingerprint(dismissCandidate);
    recordDismissed(key, fp);
    if (dismissCandidate.kind === "announcement") {
      recordAckModal(key, fp);
    } else {
      void dismissPromotion(dismissCandidate.item.id, dismissReason.trim()).catch(() => {});
    }
    setActiveCard((cur) => (cur?.kind === dismissCandidate.kind && cur.item.id === dismissCandidate.item.id ? null : cur));
    setDismissCandidate(null);
    setDismissReason("");
  }, [dismissCandidate, dismissReason, recordDismissed, recordAckModal]);

  const performAction = useCallback((action: NoticeAction) => {
    if (action.type !== NoticeActionType.OpenBrowser) return;
    void openExternalUrl(action.url).catch((e) => onActionError(e instanceof Error ? e.message : String(e)));
  }, [onActionError]);

  return {
    sidebarAnnouncements,
    sidebarPromotions,
    activeCard: visibleActiveCard,
    activeModal,
    dismissCandidate,
    dismissReason,
    readMap,
    setDismissReason,
    openCard,
    closeCard,
    openDismiss,
    closeDismiss,
    confirmDismiss,
    acknowledgeModal,
    dismissModalPermanently,
    performAction,
  };
}
