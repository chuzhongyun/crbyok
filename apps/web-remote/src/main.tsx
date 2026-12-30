import { bootstrap } from "./auth/bootstrap";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { Connection } from "./connection/state";
import "./styles/tokens.css";
import "./styles/reset.css";
import "./styles/controls.css";
import "./styles/shell.css";
import "./styles/entry.css";
import "./styles/directory.css";
import "./styles/account.css";
import "./styles/workspace.css";
import "./styles/conversation.css";
import "./styles/composer.css";
import "./styles/responsive.css";
import { initialLocale, setLocale } from "./i18n";
setLocale(initialLocale());
if (!bootstrap(false)) {
  const hash = location.hash;
  if (hash) history.replaceState(null, "", location.pathname);
  try {
    indexedDB.deleteDatabase("crbyok-web-identity");
  } catch {
    /* storage is checked before enrollment */
  }
  const connection = new Connection(hash === "#login-complete");
  window.addEventListener("focus", connection.refresh);
  window.addEventListener("online", connection.refresh);
  window.addEventListener("hashchange", () => {
    connection.disconnect();
    location.reload();
  });
  window.addEventListener("pageshow", (e) => {
    if (e.persisted) connection.disconnect();
    else void connection.refresh();
  });
  setInterval(() => {
    if (!document.hidden && !connection.get().active && connection.get().me)
      void connection.refresh();
  }, 15000);
  createRoot(document.getElementById("app")!).render(
    <App
      connection={connection}
      notice={
        hash === "#login-throttled"
          ? "throttled"
          : hash === "#login-cookies"
            ? "cookies"
            : hash === "#login-limit"
              ? "limit"
              : hash === "#login-conflict"
                ? "conflict"
                : hash === "#verify-again"
                  ? "verify"
                  : hash === "#login-failed"
                    ? "failed"
                    : hash === "#site-restricted"
                      ? "restricted"
                      : hash === "#identity-return"
                        ? "identity"
                        : hash === "#restored"
                          ? "restored"
                          : hash === "#recovery-required"
                            ? "recover"
                            : hash === "#login-required"
                              ? "login"
                              : hash && hash !== "#login-complete"
                                ? "legacy"
                                : undefined
      }
    />,
  );
}
