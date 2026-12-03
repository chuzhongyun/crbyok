import { QueryClientProvider } from "@tanstack/react-query";
import ReactDOM from "react-dom/client";
import { I18nRoot } from "./i18n/I18nRoot";
import { initializeI18n } from "./i18n/store";
import { queryClient } from "./app/queryClient";
import { preferences } from "./app/preferences";
import { applyTheme } from "./design/theme";
import "./app/performance";
import "./styles/globals.scss";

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
