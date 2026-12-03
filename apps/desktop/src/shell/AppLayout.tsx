import { Suspense, lazy, useCallback, useEffect, useRef, useState } from "react";
import type { IconifyIcon } from "@iconify/react/offline";
import { NavLink, Outlet, useLocation } from "react-router-dom";
import cursorIconUrl from "../design/assets/icons/cursor.svg";
import { openExternalUrl } from "../api/client";
import { useCursorHarness } from "../api/harness";
import { useRefreshAll } from "../api/overview";
import { dismissPromotion, fetchPromotions } from "../api/promotions";
import { AdMenu } from "./ads/AdMenu";
import { FloatingAd } from "./ads/FloatingAd";
import { adContentFingerprint, loadCachedAds, saveCachedAds } from "./ads/cache";
import { AdActionType, type AdAction, type AdSlot } from "./ads/types";
import { PageLayout } from "./layout/PageLayout";
import { Card } from "../ui/Card";
import { ConfirmDialog } from "../ui/ConfirmDialog";
import controls from "../ui/Controls.module.scss";
import { Icon } from "../ui/Icon";
import { TooltipTrigger } from "../ui/TooltipTrigger";
import { navCallsIcon, navDashboardIcon, navPluginsIcon, navRuntimeIcon, navSettingsIcon, navStorageIcon, refreshIcon } from "../ui/icons";
import { useMessage } from "../ui/message";
import { useI18n } from "../i18n/store";
import { useUpdateStore } from "../app/updateStore";
import styles from "./AppLayout.module.scss";
import { PageActionsTarget } from "./PageActions";

type NavItem = {
  path: string;
  label: string;
  icon: IconifyIcon | string;
};

type NavGroup = {
  id: string;
  label: string;
  items: NavItem[];
};

const readAdStorageKey = "crbyok:read-ad-fingerprints";
const dismissedAdStorageKey = "crbyok:dismissed-ad-fingerprints";
const OnboardingModal = lazy(() => import("./OnboardingModal").then((m) => ({ default: m.OnboardingModal })));

function loadStoredAdFingerprints(key: string): Record<string, string> {
  try {
    const value: unknown = JSON.parse(localStorage.getItem(key) ?? "{}");
    if (!value || typeof value !== "object" || Array.isArray(value)) return {};
    const entries: Record<string, string> = {};
    for (const [id, fingerprint] of Object.entries(value as Record<string, unknown>)) {
      if (typeof fingerprint === "string" && fingerprint) entries[id] = fingerprint;
    }
    return entries;
  } catch {
    return {};
  }
}

export function AppLayout() {
  const [publicTabOutageAlerted, setPublicTabOutageAlerted] = useState(false);
  const publicTabOutageAlertedRef = useRef(false);
  const { data: cursorHarness } = useCursorHarness({ watchPublicTabOutage: !publicTabOutageAlerted });
  const refreshAll = useRefreshAll();
  const [refreshing, setRefreshing] = useState(false);
  const { availableVersion } = useUpdateStore();
  const { locale } = useI18n();
  const message = useMessage();

  useEffect(() => {
    if (publicTabOutageAlertedRef.current) return;
    if ((cursorHarness?.public_tab_outage_count ?? 0) > 0) {
      publicTabOutageAlertedRef.current = true;
      setPublicTabOutageAlerted(true);
      message(
        t("内置公益 TAB 节点当前均超时或不可用，可在「系统设置 → TAB 设置」中切换直连或自定义服务。"),
        { duration: 8000 },
      );
    }
  }, [cursorHarness?.public_tab_outage_count, message]);
  const location = useLocation();
  const [leftActionTarget, setLeftActionTarget] = useState<HTMLDivElement | null>(null);
  const [rightActionTarget, setRightActionTarget] = useState<HTMLDivElement | null>(null);
  const [actionsHidden, setActionsHidden] = useState(false);
  const [ads, setAds] = useState<AdSlot[]>(() => loadCachedAds());
  const [activeAd, setActiveAd] = useState<AdSlot | null>(null);
  const [dismissCandidate, setDismissCandidate] = useState<AdSlot | null>(null);
  const [dismissReason, setDismissReason] = useState("");
  const [readAds, setReadAds] = useState(() => loadStoredAdFingerprints(readAdStorageKey));
  const [dismissedAds, setDismissedAds] = useState(() => loadStoredAdFingerprints(dismissedAdStorageKey));
  const adTriggers = useRef(new Map<string, HTMLButtonElement>());
  const closeAd = useCallback(() => setActiveAd(null), []);
  const visibleAds = ads
    .filter((ad) => {
      if (!ad.enabled || ad.placement !== "menu") return false;
      if (ad.dismissible === false) return true;
      return dismissedAds[ad.id] !== adContentFingerprint(ad);
    })
    .sort((left, right) => (right.priority ?? 0) - (left.priority ?? 0));
  const navGroups: NavGroup[] = [
    {
      id: "overview",
      label: t("概览"),
      items: [
        { path: "/", label: t("数据概览"), icon: navDashboardIcon },
        { path: "/calls", label: t("调用详细"), icon: navCallsIcon },
      ],
    },
    {
      id: "models",
      label: t("模型与插件"),
      items: [
        { path: "/harness/cursor", label: "Cursor", icon: cursorIconUrl },
        { path: "/plugins", label: t("插件配置"), icon: navPluginsIcon },
      ],
    },
    {
      id: "system",
      label: t("系统"),
      items: [
        { path: "/runtime", label: t("运行与诊断"), icon: navRuntimeIcon },
        { path: "/storage", label: t("存储管理"), icon: navStorageIcon },
        { path: "/settings", label: t("系统设置"), icon: navSettingsIcon },
      ],
    },
  ];

  useEffect(() => {
    let disposed = false;
    let pending = false;
    let lastRequestedAt = 0;
    setAds(loadCachedAds());
    setActiveAd(null);
    const refreshAds = () => {
      const now = Date.now();
      if (pending || now - lastRequestedAt < 10_000) return;
      pending = true;
      lastRequestedAt = now;
      void fetchPromotions(locale)
        .then((runtime) => {
          saveCachedAds(runtime.slots as unknown as AdSlot[]);
          if (disposed) return;
          const slots = runtime.slots as unknown as AdSlot[];
          setAds(slots);
          setActiveAd((current) => current
            ? slots.find((ad) => ad.id === current.id) ?? null
            : null);
        })
        .catch(() => {
          // Keep the current ads and local cache available when refreshing fails.
        })
        .finally(() => { pending = false; });
    };
    const refreshVisibleAds = () => {
      if (document.visibilityState === "visible") refreshAds();
    };

    refreshAds();
    window.addEventListener("focus", refreshAds);
    document.addEventListener("visibilitychange", refreshVisibleAds);
    return () => {
      disposed = true;
      window.removeEventListener("focus", refreshAds);
      document.removeEventListener("visibilitychange", refreshVisibleAds);
    };
  }, [locale]);

  const openAd = useCallback((ad: AdSlot) => {
    const fingerprint = adContentFingerprint(ad);
    setReadAds((current) => {
      if (current[ad.id] === fingerprint) return current;
      const next = { ...current, [ad.id]: fingerprint };
      try {
        localStorage.setItem(readAdStorageKey, JSON.stringify(next));
      } catch {
        // Read state remains valid for the current session when storage is unavailable.
      }
      return next;
    });
    setActiveAd((current) => current?.id === ad.id ? null : ad);
  }, []);

  const performAdAction = useCallback((action: AdAction) => {
    if (action.type !== AdActionType.OpenBrowser) return;
    void openExternalUrl(action.url)
      .catch((cause) => message(cause instanceof Error ? cause.message : String(cause)));
  }, [message]);

  const openDismissAd = useCallback((ad: AdSlot) => {
    if (ad.dismissible === false) return;
    setDismissReason("");
    setDismissCandidate(ad);
  }, []);

  const closeDismissAd = useCallback(() => {
    setDismissCandidate(null);
    setDismissReason("");
  }, []);

  const dismissAd = useCallback(() => {
    if (!dismissCandidate || dismissCandidate.dismissible === false) return;
    const dismissedId = dismissCandidate.id;
    const fingerprint = adContentFingerprint(dismissCandidate);
    const reason = dismissReason.trim();
    setDismissedAds((current) => {
      const next = { ...current, [dismissedId]: fingerprint };
      try {
        localStorage.setItem(dismissedAdStorageKey, JSON.stringify(next));
      } catch {
        // Dismissed state remains valid for the current session when storage is unavailable.
      }
      return next;
    });
    setActiveAd((current) => current?.id === dismissedId ? null : current);
    setDismissCandidate(null);
    setDismissReason("");
    void dismissPromotion(dismissedId, reason).catch(() => {
      // Dismissal is intentionally fire-and-forget so reporting never blocks the UI.
    });
  }, [dismissCandidate, dismissReason]);

  return <PageLayout className={styles.root}>
    <Card as="aside" className={styles.menuCard}>
      <nav className={styles.nav} aria-label={t("主菜单")}>
        <div className={`${styles.navList} scroll-shadow-bottom`}>
          {navGroups.map((group) => (
            <section key={group.id} aria-label={group.label}>
              <div className={styles.navGroup}>{group.label}</div>
              {group.items.map((item) => (
                <NavLink key={item.path} to={item.path} end={item.path === "/"}>
                  {typeof item.icon === "string"
                    ? <Icon src={item.icon} size="1.15em" />
                    : <Icon icon={item.icon} size="1.15em" />}
                  <span>{item.label}</span>
                  {item.path === "/harness/cursor" && cursorHarness && <span
                    className={styles.menuStatusTag}
                    data-taken={cursorHarness.settings_applied || undefined}
                  >
                    {cursorHarness.settings_applied ? t("已接管") : t("未接管")}
                  </span>}
                  {item.path === "/settings" && availableVersion && <span className={styles.menuIndicatorDot} aria-hidden="true" />}
                </NavLink>
              ))}
            </section>
          ))}
        </div>
        <AdMenu ads={visibleAds} activeAdId={activeAd?.id} dismissingAdId={dismissCandidate?.id} readAds={readAds} triggerRefs={adTriggers} onOpen={openAd} onDismiss={openDismissAd} />
      </nav>
    </Card>
    {activeAd && <FloatingAd ad={activeAd} trigger={adTriggers.current.get(activeAd.id) ?? null} onClose={closeAd} onAction={performAdAction} />}
    <ConfirmDialog
      id="dismiss-ad-dialog"
      open={dismissCandidate !== null}
      title={dismissCandidate?.kind === "announcement" ? t("不再显示此公告") : t("不再显示此广告")}
      cancelLabel={t("取消")}
      confirmLabel={t("确认")}
      onCancel={closeDismissAd}
      onConfirm={() => void dismissAd()}
    >
      <p>{dismissCandidate?.kind === "announcement" ? t("你确认不想再看到此公告吗？") : t("你确认不想再看到此广告吗？")}</p>
      <label className={styles.dismissReason}>
        <span>{t("原因（可选）")}</span>
        <textarea
          value={dismissReason}
          maxLength={2000}
          rows={4}
          placeholder={t("可以告诉我们原因")}
          onChange={(event) => setDismissReason(event.target.value)}
        />
      </label>
    </ConfirmDialog>
    <main className={styles.content}>
      <div className={styles.actionRegion} hidden={actionsHidden}>
        <Card className={styles.actions}>
          <div ref={setLeftActionTarget} className={styles.pageActions} />
          {location.pathname !== "/" && <TooltipTrigger label={t("刷新")}><button className={controls.iconButton} aria-label={t("刷新")} disabled={refreshing} onClick={() => {
            setRefreshing(true);
            void refreshAll().finally(() => setRefreshing(false));
          }}>
            <Icon className={refreshing ? controls.spin : ""} icon={refreshIcon} size="1.1em" />
          </button></TooltipTrigger>}
          <div ref={setRightActionTarget} className={styles.pageActions} />
        </Card>
      </div>
      <PageActionsTarget.Provider value={{ left: leftActionTarget, right: rightActionTarget, setHidden: setActionsHidden }}>
        <div className={styles.pageOutlet}>
          <Outlet />
        </div>
      </PageActionsTarget.Provider>
    </main>
    <Suspense fallback={null}>
      <OnboardingModal />
    </Suspense>
  </PageLayout>;
}
