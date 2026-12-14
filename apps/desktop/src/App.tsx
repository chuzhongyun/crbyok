import { useEffect, useRef } from "react";
import { HashRouter, useLocation } from "react-router-dom";
import { useUpdateCursorErrorSettings } from "./api/settings";
import { ErrorBoundary } from "./app/ErrorBoundary";
import { mark } from "./app/performance";
import { useUpdateMode } from "./app/preferences";
import { updateStore } from "./app/updateStore";
import { useI18n } from "./i18n/store";
import { AppRoutes } from "./routes";
import { ConnectionGate } from "./shell/ConnectionGate";
import { MessageProvider } from "./ui/MessageProvider";
import { TooltipProvider, useTooltip } from "./ui/Tooltip";
import { useMessage } from "./ui/message";

const AUTO_UPDATE_CHECK_INTERVAL_MS = 6 * 60 * 60 * 1_000;

export function App() {
  return (
    <ConnectionGate>
      <TooltipProvider>
        <HashRouter>
          <ShellBoundary />
        </HashRouter>
        <AppMessages />
      </TooltipProvider>
    </ConnectionGate>
  );
}

function ShellBoundary() {
  const location = useLocation();
  const { hideImmediate } = useTooltip();
  useEffect(() => {
    mark("app.ready");
  }, []);
  useEffect(() => {
    hideImmediate();
  }, [hideImmediate, location.key]);
  return (
    <ErrorBoundary resetKey={location.pathname}>
      <LocaleBackendSync />
      <AppRoutes />
    </ErrorBoundary>
  );
}

function LocaleBackendSync() {
  const { locale } = useI18n();
  const { mutateAsync } = useUpdateCursorErrorSettings();
  const lastSyncedLocale = useRef<string | null>(null);

  useEffect(() => {
    if (lastSyncedLocale.current === locale) return;
    let cancelled = false;
    void mutateAsync({ interface_locale: locale })
      .then(() => {
        if (!cancelled) lastSyncedLocale.current = locale;
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, [locale, mutateAsync]);

  return null;
}

function AppMessages() {
  const lastAutomaticUpdateCheckAt = useRef(0);
  const updateMode = useUpdateMode();
  const showMessage = useMessage();

  useEffect(() => {
    if (updateMode !== "auto") return;
    let disposed = false;
    const checkAutomatically = () => {
      const now = Date.now();
      if (now - lastAutomaticUpdateCheckAt.current < AUTO_UPDATE_CHECK_INTERVAL_MS) return;
      lastAutomaticUpdateCheckAt.current = now;
      const previousVersion = updateStore.getSnapshot().availableVersion;
      void updateStore.check({ autoDownload: true }).then((version) => {
        if (disposed || !version || version === previousVersion) return;
        const downloaded = updateStore.getSnapshot().downloadedVersion === version;
        showMessage(
          downloaded
            ? t("新版本 {version} 已下载，可重启安装", { version })
            : t("发现新版本 {version}，可在设置中安装", { version }),
          { duration: 6_000 },
        );
      }).catch(() => {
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
  }, [showMessage, updateMode]);

  return <MessageProvider />;
}
