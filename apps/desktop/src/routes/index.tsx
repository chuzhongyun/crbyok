import { Suspense } from "react";
import { Navigate, Route, Routes } from "react-router-dom";
import { lazyPage } from "./lazyPage";
import { AppFrame } from "../shell/AppFrame";
import { AppLayout } from "../shell/AppLayout";
import styles from "./RouteFallback.module.scss";

const HomePage = lazyPage("home", () => import("../features/home/HomePage").then((module) => ({ default: module.HomePage })));
const CallsPage = lazyPage("calls", () => import("../features/calls/CallsPage").then((module) => ({ default: module.CallsPage })));
const CallDetailsPage = lazyPage("call-details", () => import("../features/calls/CallDetailsPage").then((module) => ({ default: module.CallDetailsPage })));
const ProvidersPage = lazyPage("providers", () => import("../features/providers/ProvidersPage").then((module) => ({ default: module.ProvidersPage })));
const CursorHarnessPage = lazyPage("harness-cursor", () => import("../features/harnesses/cursor/CursorHarnessPage").then((module) => ({ default: module.CursorHarnessPage })));
const ClaudeCodeHarnessPage = lazyPage("harness-claude-code", () => import("../features/harnesses/ClaudeCodeHarnessPage").then((module) => ({ default: module.ClaudeCodeHarnessPage })));
const CodexHarnessPage = lazyPage("harness-codex", () => import("../features/harnesses/CodexHarnessPage").then((module) => ({ default: module.CodexHarnessPage })));
const ExtensionsPage = lazyPage("extensions", () => import("../features/extensions/ExtensionsPage").then((module) => ({ default: module.ExtensionsPage })));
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
            <Route path="providers" element={<ProvidersPage />} />
            <Route path="harness/cursor" element={<CursorHarnessPage />} />
            <Route path="harness/claude-code" element={<ClaudeCodeHarnessPage />} />
            <Route path="harness/codex" element={<CodexHarnessPage />} />
            <Route path="plugins" element={<ExtensionsPage />} />
            <Route path="settings" element={<SettingsPage />} />
          </Route>
          <Route path="*" element={<Navigate to="/" replace />} />
        </Route>
      </Routes>
    </Suspense>
  );
}
