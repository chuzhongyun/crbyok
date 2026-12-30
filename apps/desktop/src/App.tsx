import { useEffect, useRef, useState } from "react";
import { createHashRouter, RouterProvider, useNavigate, useLocation } from "react-router-dom";
import { useUpdateCursorErrorSettings } from "./api/settings";
import { ErrorBoundary } from "./app/ErrorBoundary";
import { preview, remember } from "./app/launchSnapshot";
import { mark } from "./app/performance";
import { useUpdateMode } from "./app/preferences";
import { updateStore } from "./app/updateStore";
import { useI18n } from "./i18n/store";
import { NavigationBoundary } from "./routes/useDestination";
import { AppRoutes } from "./routes";
import { ConnectedRegion } from "./shell/ConnectedRegion";
import { ConnectionProvider, useConnection } from "./shell/ConnectionProvider";
import { MessageProvider } from "./ui/MessageProvider";
import { TooltipProvider, useTooltip } from "./ui/Tooltip";
import { useMessage } from "./ui/message";

const AUTO_UPDATE_CHECK_INTERVAL_MS = 6 * 60 * 60 * 1_000;

import { startupPath, experience, readLocal, writeLocal } from "./app/experience";
const opening = { explicit: !!location.hash, previous: preview.path, instance: readLocal("last-service", "") };
const start = startupPath(preview.path);
if (start && !location.hash) window.history.replaceState(history.state, "", "#" + start);

export function App() {
  const [router] = useState(() =>
    createHashRouter([
      {
        path: "*",
        element: (
          <NavigationBoundary>
            <ShellBoundary />
          </NavigationBoundary>
        ),
      },
    ]),
  );
  return (
    <ConnectionProvider>
      <TooltipProvider>
        <RouterProvider router={router} />
        <MessageProvider />
        <AutomaticUpdates />
      </TooltipProvider>
    </ConnectionProvider>
  );
}

function ShellBoundary() {
  useI18n();
  const location = useLocation();
  const { kind, instanceId } = useConnection(),
    navigate = useNavigate();
  const initialized = useRef(false);
  useEffect(() => {
    if (kind !== "ready" || !instanceId) return;
    if (!initialized.current) {
      initialized.current = true;
      if (
        !opening.explicit &&
        location.pathname === "/" &&
        experience().start === "auto" &&
        opening.instance === instanceId &&
        opening.previous &&
        opening.previous !== "/"
      ) {
        navigate(opening.previous, { replace: true });
        return;
      }
    }
    writeLocal("last-service", instanceId);
    remember({ path: location.pathname });
  }, [instanceId, kind, location.pathname, navigate]);
  const { hideImmediate } = useTooltip();
  useEffect(() => {
    mark("app.shell-interactive");
    let frame = requestAnimationFrame(() => {
      frame = requestAnimationFrame(() => mark("app.shell-frame"));
    });
    return () => cancelAnimationFrame(frame);
  }, []);
  useEffect(() => {
    hideImmediate();
  }, [hideImmediate, location.key]);
  return (
    <ErrorBoundary resetKey={location.pathname}>
      <ConnectedRegion>
        <LocaleBackendSync />
      </ConnectedRegion>
      <AppRoutes />
    </ErrorBoundary>
  );
}

function LocaleBackendSync() {
  const { secondary, kind } = useConnection();
  const { locale } = useI18n();
  const { mutateAsync } = useUpdateCursorErrorSettings();
  const lastSyncedLocale = useRef<string | null>(null);

  useEffect(() => {
    if (!secondary || kind !== "ready" || lastSyncedLocale.current === locale) return;
    let cancelled = false;
    void mutateAsync({ interface_locale: locale })
      .then(() => {
        if (!cancelled) lastSyncedLocale.current = locale;
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, [locale, mutateAsync, kind, secondary]);

  return null;
}

function AutomaticUpdates() {
  const { background, kind } = useConnection();
  const lastAutomaticUpdateCheckAt = useRef(0);
  const updateMode = useUpdateMode();
  const showMessage = useMessage();

  useEffect(() => {
    if (!background || kind !== "ready" || updateMode !== "auto") return;
    let disposed = false;
    const checkAutomatically = () => {
      if (document.hidden) return;
      const now = Date.now();
      if (now - lastAutomaticUpdateCheckAt.current < AUTO_UPDATE_CHECK_INTERVAL_MS) return;
      lastAutomaticUpdateCheckAt.current = now;
      const previousVersion = updateStore.getSnapshot().availableVersion;
      void updateStore
        .check({ autoDownload: true })
        .then((version) => {
          if (disposed || !version || version === previousVersion) return;
          const downloaded = updateStore.getSnapshot().downloadedVersion === version;
          showMessage(
            downloaded
              ? t("新版本 {version} 已下载，可重启安装", { version })
              : t("发现新版本 {version}，可在设置中安装", { version }),
            { duration: 6_000 },
          );
        })
        .catch(() => {
          if (!disposed) lastAutomaticUpdateCheckAt.current = 0;
          // Automatic checks are best-effort; manual checks in Settings report errors.
        });
    };
    const checkWhenVisible = () => {
      if (document.visibilityState === "visible") checkAutomatically();
    };

    checkAutomatically();
    window.addEventListener("focus", checkAutomatically);
    window.addEventListener("online", checkAutomatically);
    document.addEventListener("visibilitychange", checkWhenVisible);
    const timer = window.setInterval(checkAutomatically, AUTO_UPDATE_CHECK_INTERVAL_MS);
    return () => {
      disposed = true;
      window.removeEventListener("focus", checkAutomatically);
      window.removeEventListener("online", checkAutomatically);
      document.removeEventListener("visibilitychange", checkWhenVisible);
      window.clearInterval(timer);
    };
  }, [showMessage, updateMode, background, kind]);

  return null;
}
