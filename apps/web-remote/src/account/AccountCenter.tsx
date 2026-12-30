import { ProfileForm, type Profile } from "./ProfileForm";
import { Activity } from "./Activity";
import { identityAction } from "../connection/identityAction";
import { useState, useEffect } from "react";
import { tr, currentLocale } from "../i18n";
import type { Connection } from "../connection/state";
import { request, type Me } from "../connection/account";

const pages = {
  profile: "个人资料",
  security: "登录安全",
  sessions: "网页会话",
  access: "访问授权",
  activity: "安全记录",
  privacy: "数据与隐私",
} as const;
type Item = {
  id: string;
  current?: boolean;
  expires_at: string;
  auth_time: number;
  remembered: boolean;
  label: string;
  scope: string;
  time: string;
  kind: string;
};
type Props = {
  connection: Connection;
  me: Me;
  path: string;
  go: (p: string) => void;
  dark: boolean;
  preferences: (dark: boolean, english: boolean) => void;
};
export function AccountCenter({
  connection,
  me,
  path,
  go,
  dark,
  preferences,
}: Props) {
  const page = path.slice("/account/".length);
  const [data, set] = useState<Profile | Item[]>();
  const [error, fail] = useState(false);
  const [version, refresh] = useState(0);
  const [confirmText, change] = useState("");
  const [busy, working] = useState(false);
  const [index, offset] = useState(0);
  const endpoint =
    page === "sessions"
      ? "sessions"
      : page === "access"
        ? "browsers"
        : page === "profile" || !page
          ? "account/profile"
          : null;
  useEffect(() => {
    set(undefined);
    offset(0);
    fail(false);
    change("");
    if (!endpoint) return;
    const abort = new AbortController();
    fail(false);
    request<Profile | Item[]>(endpoint, undefined, undefined, abort.signal)
      .then((value) => {
        if (!abort.signal.aborted) set(value);
      })
      .catch(() => {
        if (!abort.signal.aborted) fail(true);
      });
    return () => abort.abort();
  }, [endpoint, version]);
  async function run(action: () => Promise<void>) {
    if (busy) return;
    working(true);
    fail(false);
    try {
      await action();
      refresh((v) => v + 1);
    } catch {
      fail(true);
    } finally {
      working(false);
    }
  }
  const rows = Array.isArray(data) ? data : [];
  const profile = !Array.isArray(data) ? data : undefined;
  const { devices } = connection.get();
  const visit = (key: string) => go("/account/" + key);
  const pageSize = 12;
  function start(action: Parameters<typeof identityAction>[1]) {
    if (
      connection.dirty() &&
      !confirm(tr("重新验证会清除内存中的草稿，继续吗？"))
    )
      return;
    void run(() => identityAction(me, action));
  }
  return (
    <section className="account-center">
      <nav>
        <button onClick={() => go("/")}>← {tr("我的电脑")}</button>
        <button
          aria-current={!page ? "page" : undefined}
          onClick={() => visit("")}
        >
          {tr("我的账号")}
        </button>

        {Object.entries(pages).map(([key, label]) => (
          <button
            key={key}
            aria-current={page === key ? "page" : undefined}
            className={key === page ? "primary" : ""}
            onClick={() => visit(key)}
          >
            {tr(label)}
          </button>
        ))}
      </nav>
      <div>
        <h1>{tr(pages[page as keyof typeof pages] ?? "我的账号")}</h1>
        {error && (
          <p role="alert">
            {tr("操作未完成，请重试")}{" "}
            <button
              onClick={() => {
                fail(false);
                refresh((v) => v + 1);
              }}
            >
              {tr("重试")}
            </button>
          </p>
        )}
        {!me.recent && (
          <button onClick={() => start("reauthenticate")}>
            {tr("重新验证")}
          </button>
        )}
        {endpoint && !data && !error && <p role="status">{tr("正在同步")}</p>}
        {page === "" && profile && (
          <>
            <h2>{profile.nickname || tr("远控账号")}</h2>
            <p>{profile.email ?? tr("请重新登录以同步邮箱")}</p>
            <p>
              {me.browser_id
                ? me.scope === "per_binding"
                  ? tr("单机授权")
                  : tr("账号级授权")
                : tr("登记此浏览器")}
            </p>
            <button onClick={() => visit("security")}>{tr("登录安全")}</button>
          </>
        )}
        {page === "profile" && profile && (
          <ProfileForm
            me={me}
            data={profile}
            dark={dark}
            preferences={preferences}
          />
        )}
        {page === "security" && (
          <>
            <h2>{tr("密码与动态验证码")}</h2>
            <div className="actions">
              <button
                disabled={busy || !me.recent}
                onClick={() => start("password")}
              >
                {tr("修改密码")}
              </button>
              <button
                disabled={busy || !me.recent}
                onClick={() => start("email")}
              >
                {tr("更换邮箱")}
              </button>
              <button
                disabled={busy || !me.recent}
                onClick={() => start("add_otp")}
              >
                {tr("添加验证器")}
              </button>
            </div>
            <p>
              {tr(
                "更改凭据可能冻结远控。请保留已绑定电脑，完成强验证后在原电脑重置远控身份。旧授权将失效。",
              )}
            </p>
            <p>
              {tr(
                "请勿向任何人提供动态验证码或恢复文件。恢复文件不能代替登录验证。",
              )}
            </p>
            <button
              onClick={() =>
                location.assign("/auth/recover?locale=" + currentLocale())
              }
            >
              {tr("找回密码")}
            </button>
          </>
        )}
        {Array.isArray(data) && !rows.length && <p>{tr("暂无记录")}</p>}
        {page === "sessions" && (
          <>
            <p>{tr("结束网页会话将断开相关连接，保留浏览器登记。")}</p>
            {rows.slice(index, index + pageSize).map((v) => (
              <article key={v.id}>
                <h2>
                  {v.current ? tr("当前会话") : tr("其他会话")} ·{" "}
                  {v.id.slice(0, 8)}
                </h2>
                <p>
                  {new Date(v.auth_time * 1000).toLocaleString()} →{" "}
                  {new Date(v.expires_at).toLocaleString()}
                </p>
                <button
                  disabled={!me.recent || busy}
                  onClick={() =>
                    void run(() => connection.endSession(v.id, !!v.current))
                  }
                >
                  {tr("结束会话")}
                </button>
              </article>
            ))}
            <button
              disabled={busy || !me.recent || rows.length < 2}
              onClick={() =>
                void run(() => connection.endSession("revoke-others", false))
              }
            >
              {tr("退出其他网页会话")}
            </button>
            <button
              disabled={busy || !me.recent}
              onClick={() => {
                if (confirm(tr("退出全部网页会话？")))
                  void run(() => connection.endSession("revoke-all", true));
              }}
            >
              {tr("退出全部网页会话")}
            </button>
          </>
        )}
        {page === "access" && (
          <>
            <h2>{tr("我的电脑")}</h2>
            {devices.map((d) => (
              <p key={d.route}>
                {d.alias} · {d.id.slice(0, 8)} ·{" "}
                {d.paused
                  ? tr("已暂停，请在电脑上恢复")
                  : !d.allowed
                    ? tr("未授权")
                    : d.online
                      ? tr("在线")
                      : tr("电脑离线")}
              </p>
            ))}
            <button onClick={() => go("/")}>{tr("管理电脑")}</button>
            <h2>{tr("已登记的浏览器")}</h2>
            {rows.slice(index, index + pageSize).map((v) => (
              <article key={v.id}>
                <span>
                  {v.label} ·{" "}
                  {v.scope === "account" ? tr("账号级授权") : tr("单机授权")} ·{" "}
                  {v.id.slice(0, 8)}
                </span>
                {(me.scope === "account" || me.browser_id === v.id) && (
                  <button
                    disabled={!me.recent || busy}
                    onClick={() => {
                      if (confirm(tr("撤销此浏览器在所有电脑上的访问权限？")))
                        void run(() => connection.manage("browsers/" + v.id));
                    }}
                  >
                    {tr("撤销")}
                  </button>
                )}
              </article>
            ))}
          </>
        )}
        {page === "activity" && <Activity key={me.csrf} me={me} />}
        {rows.length > pageSize && (
          <div className="actions">
            <button
              disabled={index === 0}
              onClick={() => offset(index - pageSize)}
            >
              {tr("上一页")}
            </button>
            <button
              disabled={index + pageSize >= rows.length}
              onClick={() => offset(index + pageSize)}
            >
              {tr("下一页")}
            </button>
          </div>
        )}
        {page === "privacy" && (
          <>
            <p>
              {tr(
                "下载资料、偏好和最近 30 天的安全记录。不包含密钥、项目或对话。",
              )}
            </p>
            <button
              disabled={!me.recent || busy}
              onClick={() =>
                void run(async () => {
                  const data = await request("account/export", me);
                  const url = URL.createObjectURL(
                    new Blob([JSON.stringify(data, null, 2)], {
                      type: "application/json",
                    }),
                  );
                  const link = document.createElement("a");
                  link.href = url;
                  link.download = "crbyok-account.json";
                  link.click();
                  setTimeout(() => URL.revokeObjectURL(url), 5000);
                })
              }
            >
              {tr("导出个人资料")}
            </button>
            <h2>{tr("注销远控账号")}</h2>
            <label>
              {tr("将永久解除所有绑定并删除个人资料。输入 DELETE 确认。")}{" "}
              <input
                autoComplete="off"
                value={confirmText}
                onChange={(e) => change(e.target.value)}
              />
            </label>
            <button
              disabled={!me.recent || busy || confirmText !== "DELETE"}
              onClick={() => {
                if (confirm(tr("永久注销远控账号并移除所有电脑和浏览器？")))
                  void run(() => connection.manage("account"));
              }}
            >
              {tr("注销远控账号")}
            </button>
          </>
        )}
        {endpoint && (
          <button onClick={() => refresh((v) => v + 1)}>{tr("刷新")}</button>
        )}
      </div>
    </section>
  );
}
