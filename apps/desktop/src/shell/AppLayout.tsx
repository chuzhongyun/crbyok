import { configure, useExperience } from "../app/experience";
import { menuIcon, allIcon } from "./directory";
import { FeatureSearch } from "./FeatureSearch";
import { useTargetFocus } from "../routes/useDestination";
import { lazy, Suspense, useState } from "react";
import { NavLink, Outlet, useNavigate, useLocation } from "react-router-dom";
import { PageLayout } from "./layout/PageLayout";
import { AppNavigation, PendingClients } from "./AppNavigation";
import { ConnectionStatus } from "./ConnectionStatus";
import { ConnectedRegion } from "./ConnectedRegion";
const ConnectedNavigation = lazy(() =>
  import("./ConnectedNavigation").then((m) => ({ default: m.ConnectedNavigation })),
);
import { useUpdateMode } from "../app/preferences";
import { Icon } from "../ui/Icon";
import { navSettingsIcon, chevronLeftIcon } from "../ui/icons";
import { useUpdateStore } from "../app/updateStore";
import styles from "./AppLayout.module.scss";
import { PageActionsTarget } from "./PageActions";

export function AppLayout() {
  const location = useLocation();
  const navigate = useNavigate();
  useTargetFocus();
  const prefs = useExperience();
  const [reveal, setReveal] = useState(false);
  const isHidden = prefs.side === "hidden";
  const side = isHidden && reveal ? "shown" : prefs.side;
  const [editedRoute, setEditedRoute] = useState<string>();
  const noteInput = () => setEditedRoute(location.key);
  const idle = editedRoute !== location.key && (location.key === "default" || location.pathname === "/");
  const { availableVersion } = useUpdateStore();
  const updateMode = useUpdateMode();
  const [badges, setBadges] = useState({ remoteLabel: "", hasPluginUpdates: false });
  const [noticeTarget, setNoticeTarget] = useState<HTMLDivElement | null>(null);
  const [refreshTarget, setRefreshTarget] = useState<HTMLDivElement | null>(null);
  const [leftActionTarget, setLeftActionTarget] = useState<HTMLDivElement | null>(null);
  const [rightActionTarget, setRightActionTarget] = useState<HTMLDivElement | null>(null);
  const [actionsHidden, setActionsHidden] = useState(false);
  return (
    <PageLayout className={[styles.root, styles[side]].join(" ")}>
      {isHidden && (
        <button className={styles.reveal} aria-expanded={reveal} onClick={() => setReveal(!reveal)}>
          {t("导航")}
        </button>
      )}
      <aside className={styles.menuCard}>
        <nav className={styles.nav} aria-label={t("主菜单")}>
          <div className={styles.brand}>
            <div className={styles.wordmark} />
            <strong>CR BYOK</strong>
            <FeatureSearch />
            <button
              title={t("切换侧栏")}
              aria-label={t("切换侧栏")}
              onClick={() => {
                if (isHidden) setReveal(false);
                else
                  configure({ side: side === "text" || (side === "auto" && innerWidth > 870) ? "icons" : "text" });
              }}
            >
              <Icon icon={menuIcon} size="1.23em" />
            </button>
          </div>
          {typeof location.state?.from === "string" && /^\/(?!\/)/.test(location.state.from) && (
            <button className={styles.find} title={t("返回")} aria-label={t("返回")} onClick={() => navigate(-1)}>
              <Icon icon={chevronLeftIcon} size="1.23em" /><span>{t("返回")}</span>
            </button>
          )}
          <AppNavigation {...badges}>
            <ConnectedRegion
              fallback={
                <>
                  <div className={styles.navGroup}>{t("客户端")}</div>
                  <PendingClients />
                </>
              }
            >
              <Suspense fallback={<PendingClients />}>
                <ConnectedNavigation
                  idle={idle}
                  setBadges={setBadges}
                  noticeTarget={noticeTarget}
                  refreshTarget={refreshTarget}
                />
              </Suspense>
            </ConnectedRegion>
          </AppNavigation>
          <ConnectionStatus />
          <div className={styles.navFooter}>
            <NavLink to="/directory" title={t("个性化")} aria-label={t("个性化")}>
              <Icon icon={allIcon} size="1.23em" />
              <span>{t("个性化")}</span>
            </NavLink>
            <NavLink to="/settings" title={t("设置")} aria-label={t("设置")}>
              <Icon icon={navSettingsIcon} size="1.23em" />
              <span>{t("设置")}</span>
              {updateMode === "auto" && availableVersion && (
                <span className={styles.menuIndicatorDot} data-corner data-update-indicator aria-hidden="true" />
              )}
            </NavLink>
            <div ref={setNoticeTarget} style={{ display: "contents" }} />
          </div>
        </nav>
      </aside>
      <main className={styles.content} onPointerDownCapture={noteInput} onKeyDownCapture={noteInput}>
        <div className={styles.actionRegion} hidden={actionsHidden}>
          <div className={styles.actions}>
            <div ref={setLeftActionTarget} className={styles.pageActions} />
            <div ref={setRefreshTarget} style={{ display: "contents" }} />
            <div ref={setRightActionTarget} className={styles.pageActions} />
          </div>
        </div>
        <PageActionsTarget.Provider
          value={{ left: leftActionTarget, right: rightActionTarget, setHidden: setActionsHidden }}
        >
          <div className={styles.pageOutlet}>
            <Outlet />
          </div>
        </PageActionsTarget.Provider>
      </main>
    </PageLayout>
  );
}
