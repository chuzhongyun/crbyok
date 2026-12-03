import { Suspense } from "react";
import { Navigate, Route, Routes } from "react-router-dom";
import { lazyPage } from "./lazyPage";
import { AppFrame } from "../shell/AppFrame";
import { AppLayout } from "../shell/AppLayout";
import styles from "./RouteFallback.module.scss";

const HomePage = lazyPage("home", () => import("../features/home/HomePage").then((module) => ({ default: module.HomePage })));
const CallsPage = lazyPage("calls", () => import("../features/calls/CallsPage").then((module) => ({ default: module.CallsPage })));
const CallDetailsPage = lazyPage("call-details", () => import("../features/calls/CallDetailsPage").then((module) => ({ default: module.CallDetailsPage })));
const CursorSettingsPage = lazyPage("models", () => import("../features/models/CursorSettingsPage").then((module) => ({ default: module.CursorSettingsPage })));
const RuntimePage = lazyPage("runtime", () => import("../features/runtime/RuntimePage").then((module) => ({ default: module.RuntimePage })));
const PluginManagementPage = lazyPage("plugins", () => import("../features/plugins/PluginManagementPage").then((module) => ({ default: module.PluginManagementPage })));
const StoragePage = lazyPage("storage", () => import("../features/storage/StoragePage").then((module) => ({ default: module.StoragePage })));
const SettingsPage = lazyPage("settings", () => import("../features/settings/SettingsPage").then((module) => ({ default: module.SettingsPage })));

function RouteFallback() {
  return (
    <div className={styles.root} aria-busy="true">
      <span className={styles.spinner} aria-hidden="true" />
      <span className={styles.label}>{t("正在加载…")}</span>
    </div>
  );
}

export function AppRoutes() {
  return (
    <Suspense fallback={<RouteFallback />}>
      <Routes>
        <Route path="calls/:callId" element={<CallDetailsPage />} />
        <Route element={<AppFrame />}>
          <Route element={<AppLayout />}>
            <Route index element={<HomePage />} />
            <Route path="calls" element={<CallsPage />} />
            <Route path="harness/cursor" element={<CursorSettingsPage />} />
            <Route path="runtime" element={<RuntimePage />} />
            <Route path="plugins" element={<PluginManagementPage />} />
            <Route path="storage" element={<StoragePage />} />
            <Route path="settings" element={<SettingsPage />} />
          </Route>
          <Route path="*" element={<Navigate to="/" replace />} />
        </Route>
      </Routes>
    </Suspense>
  );
}
