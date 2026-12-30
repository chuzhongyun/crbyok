import { RailResize } from "../layout/RailResize";
import type { Selection } from "../components/ModelReadback";
import type { LinkTask } from "@crbyok/remote-ui";
import { useMemo, useRef, useState, useLayoutEffect } from "react";
import { sessions } from "../session/activity";
import { ActivityInbox } from "../components/ActivityInbox";
import { useWorkNotifications } from "../hooks/useWorkNotifications";
import { project, belongs } from "../session/target";
import { tr } from "../i18n";
import { useLayout } from "../layout/Viewport";

import type { Connection } from "../connection/state";
import { ComputerSwitcher } from "../components/ComputerSwitcher";
import { PermissionSummary } from "../components/PermissionSummary";
import { WorkspaceList } from "../components/WorkspaceList";
import { ReconnectBanner } from "../components/ReconnectBanner";
import { ConversationsScreen } from "./ConversationsScreen";
import { ChatScreen } from "./ChatScreen";

export function WorkspaceScreen({ connection }: { connection: Connection }) {
  const { live, current, status } = connection.get();
  const drafts = connection.drafts;
  const saved = current && drafts.selection(current.route);
  const layout = useLayout();
  const [inChat, enter] = useState(false);
  const [collapsed, collapse] = useState(false);
  const [root, choose] = useState(saved?.workspace ?? "");
  const [focus, pick] = useState<string | null | undefined>(saved?.sid);
  const snapshot = live?.snapshot;
  const cursor = snapshot?.clients.find((x) => x.id === "cursor");
  const workspace = project(snapshot?.workspaces ?? [], root);
  const all = useMemo(() => sessions(snapshot?.sessions ?? []), [snapshot]);
  const rows = all.filter((r) => belongs(r, workspace));
  const { unread, seen, interactions } = useWorkNotifications(
    all,
    cursor?.ready ? live?.client.id : undefined,
  );
  const sid =
    focus === undefined
      ? (rows.find((r) => !r.archived)?.session_id ?? null)
      : focus;
  const row = rows.find((r) => r.session_id === sid) ?? null;
  // Creation replaces the draft component before its receipt can be displayed.
  const [created, rememberCreation] = useState<{
    id: string;
    workspace: string;
    epoch: number;
    selection?: Selection;
  }>();
  const [inspect, show] = useState(0);
  const revealId = useRef(0);
  const watch = useMemo<{ current?: LinkTask; epoch?: number }>(
    () => ({}),
    [focus, root],
  );
  const historyId = useRef(crypto.randomUUID());
  useLayoutEffect(() => {
    const back = () => enter(history.state?.chat === historyId.current);
    window.addEventListener("popstate", back);
    return () => window.removeEventListener("popstate", back);
  }, []);
  // Lock selection once. Reordered recent activity cannot switch the write target.
  useLayoutEffect(() => {
    if (!cursor?.ready || !workspace) return;
    if (current && live?.grant.messages)
      drafts.remember(current.route, workspace, sid);
    if (!root) choose(workspace);
    if (focus === undefined) pick(sid);
  }, [cursor?.ready, workspace, root, focus, sid]);
  if (!current || !live || !snapshot)
    return (
      <ReconnectBanner
        offline={status === "offline" || status === "unavailable"}
      />
    );
  const { grant, client } = live;
  const select = (id: string | null) => {
    if (phone && !inChat) history.pushState({ chat: historyId.current }, "");
    rememberCreation(undefined);
    show(0);
    pick(id);
    enter(true);
  };
  const phone = layout === "phone";
  const navigate = (id: string, details = false) => {
    const target = all.find((r) => r.session_id === id);
    if (!target) return;
    const path = belongs(target, workspace)
      ? workspace
      : snapshot.workspaces.find((w) => belongs(target, w.path))?.path;
    if (!path) return;
    choose(path);
    select(id);
    if (details) show(++revealId.current);
  };
  const key = drafts.key(current.route, workspace, sid);
  return (
    <div
      className={
        "workbench " +
        layout +
        (collapsed ? " collapsed" : "") +
        (inChat ? " in-chat" : "")
      }
    >
      {!phone && (
        <button
          className="rail-toggle"
          aria-expanded={!collapsed}
          onClick={() => collapse(!collapsed)}
        >
          {collapsed ? tr("展开项目") : tr("收起项目")}
        </button>
      )}
      {phone && inChat && (
        <button
          className="return"
          onClick={() =>
            history.state?.chat === historyId.current
              ? history.back()
              : enter(false)
          }
        >
          {tr("‹ 项目与会话")}
        </button>
      )}
      <aside>
        <ComputerSwitcher connection={connection} />
        <details className="path-info">
          <summary>
            {live.path === "direct" ? tr("WebRTC 直连") : tr("加密中继")}
          </summary>
          <small>
            {tr("建连耗时")} {live.setupMs} ms
          </small>
          {live.path === "fallback" && (
            <p>{tr("直连不可用或连接中断，本次使用加密中继。")}</p>
          )}
        </details>
        <PermissionSummary grant={grant} />
        <ActivityInbox
          rows={all}
          unread={unread}
          pick={(id) => navigate(id, true)}
        />
        {phone && !cursor?.ready && (
          <p>{tr("已连接电脑，请在电脑上打开或检查 Cursor。")}</p>
        )}
        {phone && !workspace && cursor?.ready && (
          <p>{tr("暂无可用项目，请核对电脑端工作区授权。")}</p>
        )}
        <h2>{tr("项目")}</h2>
        <WorkspaceList
          roots={snapshot.workspaces}
          current={workspace}
          pick={(root) => {
            rememberCreation(undefined);
            choose(root);
            pick(undefined);
          }}
        />
        {grant.messages && (
          <button
            disabled={!cursor?.ready || !workspace}
            onClick={() => select(null)}
          >
            {tr("＋ 新会话")}
          </button>
        )}
        <ConversationsScreen
          all={all}
          unread={unread}
          rows={rows}
          sid={sid}
          pick={navigate}
        />
      </aside>
      {layout === "desktop" && !collapsed && <RailResize />}
      {phone && !inChat ? null : !cursor?.ready || !cursor.epoch ? (
        <section className="card">
          {tr("已连接电脑，请在电脑上打开或检查 Cursor。")}
        </section>
      ) : !workspace ? (
        <section className="card">
          {root
            ? tr("原项目已不可用，请重新选择项目。")
            : tr("暂无可用项目，请核对电脑端工作区授权。")}
        </section>
      ) : sid && !row ? (
        <section className="card">
          {tr("正在核对会话，如会话已移除，请选择其他会话。")}
          <button onClick={() => pick(undefined)}>{tr("返回最近会话")}</button>
        </section>
      ) : (
        <ChatScreen
          key={JSON.stringify([key, client.id, cursor.epoch])}
          watch={watch}
          inspect={inspect}
          seen={seen}
          interactions={interactions}
          live={live}
          computer={current.alias}
          workspace={workspace}
          row={row}
          epoch={cursor.epoch}
          drafts={drafts}
          draftId={key}
          firstReceipt={
            created &&
            created.id === sid &&
            created.workspace === workspace &&
            created.epoch === cursor.epoch
              ? created
              : undefined
          }
          created={(id, selection) => {
            select(id);
            rememberCreation({ id, workspace, epoch: cursor.epoch, selection });
          }}
        />
      )}
    </div>
  );
}
