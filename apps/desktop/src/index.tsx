import { connectionState, subscribeConnection } from "./api/session";
import { onlineManager, QueryClientProvider } from "@tanstack/react-query";
import ReactDOM from "react-dom/client";
import { I18nRoot } from "./i18n/I18nRoot";
import { initializeI18n } from "./i18n/store";
import { queryClient } from "./app/queryClient";
import { preferences } from "./app/preferences";
import { applyTheme } from "./design/theme";
import "./app/performance";
import "./styles/globals.scss";

// Loopback availability is independent of Internet connectivity.
onlineManager.setEventListener(setOnline => {
  // Resume only after ConnectionProvider has removed the previous instance.
  const sync = () => { if (connectionState().kind !== "ready") setOnline(false); };
  sync();
  return subscribeConnection(sync);
});

applyTheme(preferences.getSnapshot().theme);
document.documentElement.dataset.mode = preferences.getSnapshot().mode;
preferences.subscribe(() => {
  document.documentElement.dataset.mode = preferences.getSnapshot().mode;
});

void initializeI18n().finally(() => {
  ReactDOM.createRoot(document.getElementById("root")!).render(
    <QueryClientProvider client={queryClient}>
      <I18nRoot />
    </QueryClientProvider>,
  );
});
