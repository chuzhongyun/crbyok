import { Mark } from "./components/Mark";
import { ReviewPage, SiteStatus } from "./account/Site";
import { lazy, Suspense, useState, useEffect } from "react";
import { useViewport } from "./layout/Viewport";
import { currentLocale, saveLocale, tr } from "./i18n";
import { useSyncExternalStore } from "react";
import { request } from "./connection/account";
import type { Connection } from "./connection/state";
import { ConnectionStatus } from "./components/ConnectionStatus";
const WorkspaceScreen = lazy(() =>
  import("./screens/WorkspaceScreen").then((m) => ({
    default: m.WorkspaceScreen,
  })),
);
import { AccountCenter } from "./account/AccountCenter";
import { ComputersScreen } from "./screens/ComputersScreen";

import { WelcomeScreen } from "./screens/WelcomeScreen";
export function App({
  connection,
  notice,
}: {
  connection: Connection;
  notice?:
    | "restricted"
    | "login"
    | "legacy"
    | "conflict"
    | "limit"
    | "verify"
    | "failed"
    | "throttled"
    | "cookies"
    | "recover"
    | "restored"
    | "identity";
}) {
  useViewport();
  useEffect(() => {
    function prevent(e: BeforeUnloadEvent) {
      if (connection.dirty()) {
        e.preventDefault();
        e.returnValue = true;
      }
    }
    window.addEventListener("beforeunload", prevent);
    return () => window.removeEventListener("beforeunload", prevent);
  }, [connection]);
  const [english, lang] = useState(currentLocale() === "en");
  const [dark, theme] = useState(() => {
    try {
      const saved = localStorage.getItem("crbyok-theme");
      if (saved === "light" || saved === "dark") return saved === "dark";
    } catch {
      /* Optional preference */
    }
    return matchMedia("(prefers-color-scheme: dark)").matches;
  });
  const { me, active, failed, status, current } = useSyncExternalStore(
    connection.subscribe,
    connection.get,
  );
  const [path, setPath] = useState(location.pathname);
  function preferences(dark: boolean, english: boolean) {
    saveLocale(english);
    lang(english);
    theme(dark);
    try {
      localStorage.setItem("crbyok-theme", dark ? "dark" : "light");
    } catch {}
  }
  function go(next: string) {
    if (next !== location.pathname) history.pushState(null, "", next);
    setPath(next);
    connection.leaveWorkspace();
  }
  useEffect(() => {
    const back = () => {
      // Mobile chat navigation owns same-path history entries.
      if (location.pathname === path) return;
      setPath(location.pathname);
      connection.leaveWorkspace();
    };
    window.addEventListener("popstate", back);
    return () => window.removeEventListener("popstate", back);
  }, [connection, path]);
  useEffect(() => {
    if (!me) return;
    const abort = new AbortController();
    void request<{ locale?: string; theme?: string }>(
      "account/profile",
      undefined,
      undefined,
      abort.signal,
    )
      .then((p) => {
        if (!abort.signal.aborted && p.locale && p.theme)
          preferences(p.theme === "dark", p.locale === "en");
      })
      .catch(() => {});
    return () => abort.abort();
  }, [me?.csrf]);
  return (
    <div className="app" data-theme={dark ? "dark" : "light"}>
      <header>
        <strong className="brand">
          <Mark />
          CR BYOK <span>{tr("Web 远控")}</span>
        </strong>
        {current && (
          <span className="alias" title={current.alias}>
            {current.alias}
          </span>
        )}
        {status !== "idle" && <ConnectionStatus status={status} />}
        <button
          className="pref"
          aria-label="Language"
          onClick={() => {
            saveLocale(!english);
            lang(!english);
          }}
        >
          {english ? "中文" : "EN"}
        </button>
        <button
          className="pref"
          aria-label={tr("深色模式")}
          aria-pressed={dark}
          onClick={() => {
            theme(!dark);
            try {
              localStorage.setItem("crbyok-theme", dark ? "light" : "dark");
            } catch {
              /* Optional preference */
            }
          }}
        >
          {dark ? "☀" : "☾"}
        </button>
        {me && !path.startsWith("/account/") && (
          <button onClick={() => go("/account/")}>{tr("我的账号")}</button>
        )}
        {active && (
          <button
            onClick={() => {
              if (
                !connection.dirty() ||
                confirm(
                  tr(
                    "本页有未发送的草稿或待确认的消息。断开将清除这些内容，仍然断开吗？",
                  ),
                )
              )
                connection.disconnect();
            }}
          >
            {tr("断开")}
          </button>
        )}
      </header>
      <main>
        {!current && <SiteStatus />}
        {notice === "restricted" ? (
          <p role="alert">{tr("当前站点限制接入，请稍后重新登录。")}</p>
        ) : (
          notice &&
          (notice === "identity" ? (
            <p role="status">
              {tr(
                "已返回账号页。请核对验证邮件及安全记录，凭据更改后可能需重新登录并恢复远控。",
              )}
            </p>
          ) : notice === "recover" ? (
            <section className="card" role="alert">
              <h1>{tr("恢复远控访问")}</h1>
              <p>
                {tr(
                  "如果曾经绑定过电脑，请在原电脑验证并重置远控身份。无法证明从未绑定的账号不能在网页解冻。",
                )}
              </p>
              <button
                onClick={() =>
                  location.assign("/auth/restore?locale=" + currentLocale())
                }
              >
                {tr("从未绑定电脑，重新验证并恢复")}
              </button>
            </section>
          ) : notice === "restored" ? (
            <p role="status">{tr("恢复完成，请重新登录")}</p>
          ) : (
            <p role="alert">
              {notice === "conflict"
                ? tr("其他标签页已登录。请先退出当前账号，再切换身份。")
                : notice === "limit"
                  ? tr("登录页面过多，请完成已有登录或等待五分钟再试。")
                  : notice === "verify"
                    ? tr(
                        "登录验证未完成。若刚绑定验证器，请使用密码和下一组验证码登录。",
                      )
                    : notice === "throttled"
                      ? tr("登录请求过于频繁，请等待 10 秒后重试。")
                      : notice === "cookies"
                        ? tr(
                            "无法确认登录 Cookie。请允许本站使用 Cookie，再从当前页面重试。",
                          )
                        : notice === "failed"
                          ? tr(
                              "暂时无法完成登录。请检查网络连接后重试，若仍失败请联系站长。",
                            )
                          : notice === "legacy"
                            ? tr("旧邀请已停用，请登录后在电脑上绑定")
                            : tr("请使用密码和动态验证码完成登录")}
            </p>
          ))
        )}
        {path === "/account/review" ? (
          <ReviewPage />
        ) : current ? (
          <Suspense
            fallback={<section className="card">{tr("正在同步")}</section>}
          >
            <WorkspaceScreen key={current.route} connection={connection} />
          </Suspense>
        ) : failed ? (
          <section className="card">
            <h1>{tr("暂时无法读取账号信息")}</h1>
            <button onClick={connection.refresh}>{tr("重试")}</button>
            {me && (
              <button onClick={connection.logout}>
                {me.browser_id ? tr("退出并撤销此浏览器") : tr("退出登录")}
              </button>
            )}
          </section>
        ) : me ? (
          path.startsWith("/account/") ? (
            <AccountCenter
              key={path + me.csrf}
              path={path}
              connection={connection}
              me={me}
              dark={dark}
              preferences={preferences}
              go={go}
            />
          ) : (
            <ComputersScreen connection={connection} />
          )
        ) : status === "contacting" ? (
          <section className="card">{tr("正在联系平台")}</section>
        ) : (
          <WelcomeScreen />
        )}
      </main>
    </div>
  );
}
