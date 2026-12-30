import { useState } from "react";
import { BrowserRequest } from "./BrowserRequest";
import { tr } from "../i18n";
import type { Connection } from "../connection/state";
import { BrowserTrustScreen } from "./BrowserTrustScreen";

export function ComputersScreen({ connection }: { connection: Connection }) {
  const [preferred, choose] = useState<string>();
  const { me, devices, trusted } = connection.get();
  if (!me) return null;
  return (
    <section className="directory">
      <header>
        <h1>{tr("我的电脑")}</h1>
        <p>
          {tr("账号")} · {me.account_id.slice(0, 8)}
        </p>
        {trusted && (
          <small className="trusted">
            ✓ {tr("已登记的浏览器")} ·{" "}
            {me.scope === "per_binding" ? tr("单机授权") : tr("账号级授权")}
          </small>
        )}
      </header>
      {!trusted && <BrowserTrustScreen connection={connection} />}
      {!devices.length && <p>{tr("还没有绑定电脑")}</p>}
      {[...devices]
        .sort(
          (a, b) =>
            Number(b.online && !b.paused) - Number(a.online && !a.paused) ||
            a.label.localeCompare(b.label) ||
            a.id.localeCompare(b.id),
        )
        .map((d) => (
          <article key={d.route} data-online={d.online && !d.paused}>
            <svg
              aria-hidden="true"
              width="32"
              height="32"
              viewBox="0 0 24 24"
              fill="none"
              stroke="currentColor"
              strokeWidth="1.6"
              strokeLinecap="round"
            >
              <rect x="2" y="3" width="20" height="14" rx="2" />
              <path d="M12 17v4m-5 0h10" />
            </svg>
            <div>
              <h2>{d.label}</h2>
              {devices.some(
                (other) => other.id !== d.id && other.label === d.label,
              ) && (
                <details>
                  <summary>
                    {tr("电脑标识")} · {d.id.slice(0, 8)}
                  </summary>
                  <code>{d.id}</code>
                </details>
              )}
              <p>
                {d.paused
                  ? tr("已暂停，请在电脑上恢复")
                  : d.online
                    ? tr("在线")
                    : tr("电脑离线")}
                {d.last_seen
                  ? " · " +
                    tr("最近在线") +
                    " " +
                    new Date(d.last_seen).toLocaleString()
                  : ""}
              </p>
            </div>
            <div className="actions">
              {d.rtc &&
                trusted &&
                d.allowed !== false &&
                d.online &&
                !d.paused && (
                  <div className="route-choice">
                    <label>
                      <input
                        type="checkbox"
                        checked={preferred === d.route}
                        onChange={(e) =>
                          choose(e.target.checked ? d.route : undefined)
                        }
                      />{" "}
                      {tr("优先直连，失败时中继")}
                    </label>
                    <small>
                      {preferred === d.route
                        ? tr("双方可能获知对方的网络地址。")
                        : tr("仅使用加密中继")}
                    </small>
                  </div>
                )}
              {d.can_request &&
                d.online &&
                !d.paused &&
                (!me.browser_id || trusted) && (
                  <BrowserRequest
                    key={me.csrf}
                    me={me}
                    pc={d}
                    changed={connection.enrollmentChanged}
                  />
                )}
              {d.allowed === false && !d.can_request && d.online && (
                <small>{tr("请更新桌面端或使用恢复文件")}</small>
              )}
              <button
                className="primary"
                disabled={
                  d.allowed === false || !trusted || !d.online || d.paused
                }
                onClick={() => connection.connect(d, preferred === d.route)}
              >
                {tr("连接")}
              </button>
              {me.scope === "per_binding" && d.grant && (
                <button
                  onClick={() => {
                    if (confirm(tr("撤销此浏览器对这台电脑的访问权限？")))
                      void connection.manage(
                        "browsers/" + me.browser_id + "/grants/" + d.id,
                      );
                  }}
                >
                  {tr("撤销此电脑授权")}
                </button>
              )}
              {me.scope === "account" && (
                <details>
                  <summary>{tr("管理电脑")}</summary>
                  <button
                    className="manage"
                    onClick={() => {
                      if (confirm(tr("移除后必须在该电脑重新绑定，继续吗？")))
                        void connection.manage("computers/" + d.id);
                    }}
                  >
                    {tr("移除此电脑")}
                  </button>
                </details>
              )}
            </div>
          </article>
        ))}
      <footer>
        <button onClick={connection.refresh}>{tr("刷新")}</button>
        <button onClick={connection.logout}>
          {me.browser_id ? tr("退出并撤销此浏览器") : tr("退出登录")}
        </button>
      </footer>
    </section>
  );
}
