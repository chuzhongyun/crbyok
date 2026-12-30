import { useEffect, useState } from "react";
import { tr } from "../i18n";
import { request, type Me } from "../connection/account";
type Item = { id: string; kind: string; time: string; read: boolean };
const kinds: Record<string, Parameters<typeof tr>[0]> = {
  identity_reset: "已重置账号信任",
  empty_recovery: "账号已恢复",
  reauthenticated: "已重新验证",
  login: "登录成功",
  preferences: "偏好已更新",
  personal_export: "导出个人资料",
  session_ended: "会话已结束",
  browser_requested: "申请访问此电脑",
  browser_rejected: "电脑已拒绝申请",
  browser_approved: "审批通过",
  browser_granted: "授权已生效",
  browser_grant_removed: "撤销此电脑授权",
  registered: "登记此浏览器",
  resumed: "恢复登录",
  browser_revoked: "浏览器授权已撤销",
  bound: "绑定电脑",
  removed: "移除此电脑",
  frozen: "账号已冻结",
  logout_all: "退出全部网页会话",
  logout: "退出登录",
};
export function Activity({ me }: { me: Me }) {
  const [kind, filter] = useState(""),
    [cursors, page] = useState<string[]>([]),
    [rows, show] = useState<Item[]>(),
    [error, fail] = useState(false),
    [version, retry] = useState(0);
  useEffect(() => {
    const ac = new AbortController(),
      params = new URLSearchParams();
    if (kind) params.set("kind", kind);
    if (cursors.length) params.set("before", cursors[cursors.length - 1]);
    show(undefined);
    fail(false);
    request<Item[]>(
      "security-events" + (params.size ? "?" + params : ""),
      undefined,
      undefined,
      ac.signal,
    )
      .then((items) => {
        if (!ac.signal.aborted) show(items);
      })
      .catch(() => {
        if (!ac.signal.aborted) fail(true);
      });
    return () => ac.abort();
  }, [kind, cursors, version]);
  async function mark(id: string) {
    try {
      await request("security-events/" + id + "/read", me, {});
      show((items) =>
        items?.map((item) => (item.id === id ? { ...item, read: true } : item)),
      );
    } catch {
      fail(true);
    }
  }
  return (
    <section>
      <p>{tr("最近 30 天")}</p>
      <label>
        {tr("记录类型")}{" "}
        <select
          value={kind}
          onChange={(e) => {
            filter(e.target.value);
            page([]);
          }}
        >
          <option value="">{tr("所有类型")}</option>
          {Object.entries(kinds).map(([key, value]) => (
            <option key={key} value={key}>
              {tr(value)}
            </option>
          ))}
        </select>
      </label>
      {error && (
        <button onClick={() => retry((n) => n + 1)}>
          {tr("平台暂不可用")} · {tr("重试")}
        </button>
      )}
      {rows?.length === 0 && <p>{tr("没有符合条件的记录")}</p>}
      {rows?.slice(0, 12).map((v) => (
        <p key={v.id}>
          <time dateTime={v.time}>{new Date(v.time).toLocaleString()}</time> ·{" "}
          {tr(kinds[v.kind] ?? "安全事件")} ·{" "}
          {v.read ? (
            tr("已读")
          ) : (
            <button onClick={() => void mark(v.id)}>{tr("标记已读")}</button>
          )}
        </p>
      ))}
      <div className="actions">
        <button
          disabled={!cursors.length}
          onClick={() => page(cursors.slice(0, -1))}
        >
          {tr("上一页")}
        </button>
        <button
          disabled={!rows || rows.length <= 12}
          onClick={() => rows && page([...cursors, rows[11].id])}
        >
          {tr("下一页")}
        </button>
      </div>
    </section>
  );
}
