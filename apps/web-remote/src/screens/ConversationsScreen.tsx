import { tr } from "../i18n";
import { useState } from "react";
import type { LinkSessionSummary as Row } from "@crbyok/remote-ui";
import { activity } from "../session/activity";
import { ConversationList } from "../components/ConversationList";

export function ConversationsScreen({
  rows,
  all,
  unread,
  sid,
  pick,
}: {
  rows: Row[];
  all: Row[];
  unread: Set<string>;
  sid: string | null;
  pick: (id: string) => void;
}) {
  const [query, search] = useState("");
  const [global, scope] = useState(false);
  const [filter, select] = useState("all");
  const matches = (global ? all : rows).filter((r) => {
    if (filter === "archived" ? !r.archived : r.archived) return false;
    if (filter === "unread" && !unread.has(r.session_id)) return false;
    if (
      !["all", "unread", "archived"].includes(filter) &&
      activity(r) !== filter
    )
      return false;
    return [r.title, r.preview, r.workspace_path, ...(r.workspace_paths ?? [])]
      .join(" ")
      .toLowerCase()
      .includes(query.trim().toLowerCase());
  });
  return (
    <>
      <div className="section-title">
        <h2>{tr("最近活动")}</h2>
        <small>{matches.length}</small>
      </div>
      <input
        aria-label={tr("搜索会话")}
        placeholder={tr("搜索标题或摘要")}
        type="search"
        value={query}
        onChange={(e) => search(e.target.value)}
      />
      <div className="filters">
        <select
          aria-label={tr("搜索范围")}
          value={global ? "all" : "local"}
          onChange={(e) => scope(e.target.value === "all")}
        >
          <option value="local">{tr("当前项目")}</option>
          <option value="all">{tr("已授权项目")}</option>
        </select>
        <select
          aria-label={tr("筛选会话")}
          value={filter}
          onChange={(e) => select(e.target.value)}
        >
          <option value="all">{tr("全部")}</option>
          <option value="pending">{tr("待我处理")}</option>
          <option value="running">{tr("运行中")}</option>
          <option value="unread">{tr("未读")}</option>
          <option value="failed">{tr("失败")}</option>
          <option value="completed">{tr("完成")}</option>
          <option value="archived">{tr("已归档")}</option>
        </select>
      </div>
      <ConversationList
        rows={matches}
        sid={sid}
        pick={pick}
        global={global}
        unread={unread}
      />
    </>
  );
}
