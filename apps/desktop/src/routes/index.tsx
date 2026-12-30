import { Suspense, type ReactNode } from "react";
import { Navigate, Route, Routes, useLocation } from "react-router-dom";
import { lazyPage } from "./lazyPage";
import { AppFrame } from "../shell/AppFrame";
import { AppLayout } from "../shell/AppLayout";
import { RoutePlaceholder } from "../shell/RoutePlaceholder";
import { ConnectionStatus } from "../shell/ConnectionStatus";
import { ErrorBoundary } from "../app/ErrorBoundary";

const HomePage = lazyPage("home", () =>
  import("../features/home/HomePage").then((module) => ({ default: module.HomePage })),
);
const UsagePage = lazyPage("usage", () =>
  import("../features/usage/UsagePage").then((m) => ({ default: m.UsagePage })),
);
const DesktopPage = lazyPage(
  "harness-claude-desktop",
  () => import("../features/harnesses/ClaudeDesktopHarnessPage"),
);
const ApiPage = lazyPage("api-service", () => import("../features/api-service/ApiServicePage"));
const DirectoryPage = lazyPage("directory", () => import("../shell/DirectoryPage"));
const SetupPage = lazyPage("setup", () => import("../features/onboarding/SetupPage"));
const HistoryPage = lazyPage("history", () => import("../features/history/HistoryPage"));
const DiscoveryPage = lazyPage("discovery", () => import("../features/models/DiscoveryPage"));
const CallsPage = lazyPage("calls", () =>
  import("../features/calls/CallsPage").then((module) => ({ default: module.CallsPage })),
);
const CallDetailsPage = lazyPage("call-details", () =>
  import("../features/calls/CallDetailsPage").then((module) => ({ default: module.CallDetailsPage })),
);
const RoutingGroupsPage = lazyPage("routing-groups", () => import("../features/routing-groups/RoutingGroupsPage"));
const ModelsPage = lazyPage("models", () => import("../features/models/ModelsPage"));
const ProvidersPage = lazyPage("providers", () =>
  import("../features/providers/ProvidersPage").then((module) => ({ default: module.ProvidersPage })),
);
const CursorHarnessPage = lazyPage("harness-cursor", () =>
  import("../features/harnesses/cursor/CursorHarnessPage").then((module) => ({
    default: module.CursorHarnessPage,
  })),
);
const ClaudeCodeHarnessPage = lazyPage("harness-claude-code", () =>
  import("../features/harnesses/ClaudeCodeHarnessPage").then((module) => ({
    default: module.ClaudeCodeHarnessPage,
  })),
);
const CodexHarnessPage = lazyPage("harness-codex", () =>
  import("../features/harnesses/CodexHarnessPage").then((module) => ({ default: module.CodexHarnessPage })),
);
const RemoteControlPage = lazyPage("remote", () =>
  import("../features/remote/RemoteControlPage").then((module) => ({ default: module.RemoteControlPage })),
);
const ExtensionsPage = lazyPage("extensions", () =>
  import("../features/extensions/ExtensionsPage").then((module) => ({ default: module.ExtensionsPage })),
);
const SettingsPage = lazyPage("settings", () =>
  import("../features/settings/SettingsPage").then((module) => ({ default: module.SettingsPage })),
);

function Page({ children }: { children: ReactNode }) {
  const { pathname } = useLocation();
  return (
    <ErrorBoundary resetKey={pathname}>
      <Suspense fallback={<RoutePlaceholder />}>{children}</Suspense>
    </ErrorBoundary>
  );
}

export function AppRoutes() {
  return (
    <Routes>
      <Route
        path="calls/:callId"
        element={
          <>
            <ConnectionStatus />
            <Page>
              <CallDetailsPage />
            </Page>
          </>
        }
      />
      <Route element={<AppFrame />}>
        <Route element={<AppLayout />}>
          <Route
            path="usage"
            element={
              <Page>
                <UsagePage />
              </Page>
            }
          />
          <Route
            path="directory"
            element={
              <Page>
                <DirectoryPage />
              </Page>
            }
          />
          <Route
            path="setup"
            element={
              <Page>
                <SetupPage />
              </Page>
            }
          />
          <Route
            path="api-service"
            element={
              <Page>
                <ApiPage />
              </Page>
            }
          />
          <Route
            path="history"
            element={
              <Page>
                <HistoryPage />
              </Page>
            }
          />
          <Route
            path="trash"
            element={
              <Page>
                <HistoryPage />
              </Page>
            }
          />
          <Route
            path="discovery"
            element={
              <Page>
                <DiscoveryPage />
              </Page>
            }
          />
          <Route
            index
            element={
              <Page>
                <HomePage />
              </Page>
            }
          />
          <Route
            path="calls"
            element={
              <Page>
                <CallsPage />
              </Page>
            }
          />
          <Route
            path="routing-groups"
            element={
              <Page>
                <RoutingGroupsPage />
              </Page>
            }
          />
          <Route
            path="models"
            element={
              <Page>
                <ModelsPage />
              </Page>
            }
          />
          <Route
            path="providers"
            element={
              <Page>
                <ProvidersPage />
              </Page>
            }
          />
          <Route
            path="harness/cursor"
            element={
              <Page>
                <CursorHarnessPage />
              </Page>
            }
          />
          <Route
            path="harness/claude-code"
            element={
              <Page>
                <ClaudeCodeHarnessPage />
              </Page>
            }
          />
          <Route
            path="harness/claude-desktop"
            element={
              <Page>
                <DesktopPage />
              </Page>
            }
          />
          <Route
            path="harness/codex"
            element={
              <Page>
                <CodexHarnessPage />
              </Page>
            }
          />
          <Route
            path="remote"
            element={
              <Page>
                <RemoteControlPage />
              </Page>
            }
          />
          <Route
            path="plugins"
            element={
              <Page>
                <ExtensionsPage />
              </Page>
            }
          />
          <Route
            path="settings"
            element={
              <Page>
                <SettingsPage />
              </Page>
            }
          />
        </Route>
        <Route path="*" element={<Navigate to="/" replace />} />
      </Route>
    </Routes>
  );
}
