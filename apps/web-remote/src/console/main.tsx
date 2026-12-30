import {
  staffEvents,
  announceStaffChange,
  confirmedSession,
} from "../auth/session";
import { bootstrap } from "../auth/bootstrap";
import { createRoot } from "react-dom/client";
import { useState, useEffect } from "react";
import { api, Failure, type Staff } from "./api";
import { t, switchLanguage } from "./text";
import { rememberAction } from "./Receipt";
import { Dashboard } from "./Dashboard";
import "../styles/tokens.css";
import "../styles/reset.css";
import "../styles/controls.css";
import "../styles/entry.css";
import "./style.css";
function loginMessage(hash: string) {
  switch (hash) {
    case "#connection-failed":
      return t(
        "连接中断，恢复网络后请刷新。",
        "Network unavailable. Refresh once connected.",
      );
    case "#login-conflict":
      return t(
        "另一页已完成员工登录，请确认当前身份。",
        "Another tab signed in. Check the current staff identity.",
      );
    case "#login-throttled":
      return t(
        "登录请求过于频繁，请等待 10 秒后重试。",
        "Too many sign-in requests. Wait 10 seconds and try again.",
      );
    case "#login-cookies":
      return t(
        "无法确认登录 Cookie。请允许本站使用 Cookie，再从当前页面重试。",
        "We couldn't verify the sign-in cookie. Allow cookies for this site and try again from this page.",
      );
    case "#login-limit":
      return t(
        "登录页面过多，请完成已有登录或等待五分钟再试。",
        "Too many attempts. Finish a pending sign-in or wait five minutes.",
      );
    case "#login-expired":
      return t(
        "登录已过期或链接已失效。请关闭旧登录页，从这里重新登录。",
        "This sign-in has expired or the link is invalid. Close other sign-in tabs and start again here.",
      );
    case "#verify-again":
      return t(
        "验证尚未完成。若刚绑定验证器，请等下一组动态验证码出现，再用密码和新验证码登录。",
        "Verification is incomplete. If you just set up your authenticator, wait for the next code and sign in with your password and that new code.",
      );
    case "#login-failed":
      return t(
        "无法验证登录结果。请重新登录，若仍失败，请联系站长检查身份服务。",
        "We could not verify this sign-in. Try again or ask the site owner to check the identity service.",
      );
    case "#staff-unavailable":
      return t(
        "暂时无法进入后台。请确认使用了正确的员工账号，或联系站长检查访问权限和同步状态。",
        "Access is unavailable. Check your staff account or ask the site owner to check access and synchronization.",
      );
  }
}

function App() {
  const [reason, setReason] = useState(() => location.hash);
  const message = loginMessage(reason);
  useEffect(() => {
    if (message || reason === "#login-complete")
      history.replaceState(null, "", location.pathname);
  }, [message, reason]);
  const [me, set] = useState<Staff | null>(),
    [language, change] = useState(0);
  useEffect(() => {
    let generation = 0;
    let first = true;
    const sync = () => {
      const ticket = ++generation;
      void confirmedSession(
        () => api<Staff>("me"),
        first && reason === "#login-complete",
        (e) =>
          e instanceof Failure && e.status === 401 && ticket === generation,
      )
        .then((staff) => {
          if (ticket !== generation) return;
          if (first && location.pathname === "/console/" && !message) {
            let target = null;
            try {
              target = sessionStorage.getItem("staff.return");
              sessionStorage.removeItem("staff.return");
            } catch {
              /* No persistence. */
            }
            if (
              target &&
              /^(users|cases|site|security|approvals|staff|audit|health)$/.test(
                target,
              )
            )
              history.replaceState(null, "", "/console/" + target);
          }
          setReason((previous) =>
            previous === "#connection-failed" ? "" : previous,
          );
          set((old) =>
            old &&
            old.id === staff.id &&
            old.csrf === staff.csrf &&
            old.role === staff.role &&
            old.recent === staff.recent
              ? old
              : staff,
          );
          if (first) announceStaffChange();
          first = false;
        })
        .catch((e) => {
          if (ticket !== generation) return;
          if (!(e instanceof Failure && e.status === 401)) {
            setReason("#connection-failed");
            set((old) => old ?? null);
            return;
          }
          rememberAction();
          set(null);
          first = false;
        });
    };
    const stop = staffEvents(sync);
    window.addEventListener("staff-expired", sync);
    sync();
    return () => {
      ++generation;
      stop();
      window.removeEventListener("staff-expired", sync);
    };
  }, []);
  useEffect(() => {
    document.documentElement.lang = t("zh-CN", "en");
    document.title = "CR BYOK · " + t("网站管理", "Site administration");
  }, [language]);
  return (
    <>
      <button
        className="language"
        onClick={() => {
          switchLanguage();
          change(language + 1);
        }}
      >
        {t("English", "简体中文")}
      </button>
      {me && !message ? (
        <Dashboard
          key={me.id + me.csrf + me.role}
          me={me}
          expire={() => set(null)}
        />
      ) : me !== undefined ? (
        <main className="signin">
          <strong>CR BYOK</strong>
          <h1>{t("网站管理", "Site administration")}</h1>
          <p role="status">
            {message ??
              t(
                "请使用独立的员工身份和动态验证码登录。建议使用单独的浏览器配置文件。",
                "Use a staff identity and a one-time code in a separate browser profile.",
              )}
          </p>
          <a className="primary" href="/console/auth/login">
            {message
              ? t("重新登录", "Sign in again")
              : t("管理员登录", "Staff sign-in")}
          </a>
          {me && reason !== "#connection-failed" && (
            <button onClick={() => setReason("")}>
              {t("返回后台", "Return to console")}
            </button>
          )}
        </main>
      ) : (
        <p role="status">{t("正在验证身份…", "Checking identity…")}</p>
      )}
    </>
  );
}
if (!bootstrap(true))
  createRoot(document.getElementById("app")!).render(<App />);
