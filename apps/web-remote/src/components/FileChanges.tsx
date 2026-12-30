import { tr } from "../i18n";
import { useState } from "react";
import {
  canKeep,
  canUndo,
  describeUndo,
  reviewNote,
  type LinkFileChange,
  type SessionView,
} from "@crbyok/remote-ui";
import type { Live } from "../connection/state";
import { reviewAllowed } from "../session/permissions";
import { DiffViewer } from "./DiffViewer";
import { FilePreview } from "./FilePreview";
export function FileChanges({
  live,
  view,
  epoch,
  roots,
  tasks,
  refresh,
}: {
  live: Live;
  view: SessionView;
  epoch: number;
  roots: string[];
  tasks: number;
  refresh: () => void;
}) {
  const labels = {
    confirmUndoAll: tr("确认撤销以下文件的改动？"),
    keptBase: tr("恢复到上次保留的内容"),
    deleteCount: tr("将删除已确认的新文件数量"),
    reviewWait: tr("等待会话与任务结束"),
    unavailableBase: tr("文件不可读或归属不明，暂不可操作"),
    keepOnly: tr("缺少可靠原文或电脑另有修改，只能手动保留"),
    truncatedDiff: tr("差异已截断"),
  };
  const files = view.file_changes ?? [];
  const [busy, set] = useState(false);
  const [note, notify] = useState("");
  const pending =
    view.state !== "idle" ||
    !!view.active_turn_id ||
    !!view.queued_turns?.length ||
    !!tasks;
  async function apply(rows: LinkFileChange[], undo: boolean) {
    if (
      busy ||
      document.hidden ||
      !reviewAllowed(live.grant, view, tasks, rows, undo)
    )
      return;
    if (undo && !confirm(describeUndo(rows, labels))) return;
    if (
      !undo &&
      rows.some((f) => !f.matches_cursor || !f.restorable) &&
      !confirm(
        tr("请确认已核对当前磁盘版本。保留后将以此版本为准。\n") +
          rows.map((f) => f.path).join("\n"),
      )
    )
      return;
    set(true);
    try {
      const result = await live.client.request<{ conflicts: string[] }>(
        undo ? "undo" : "keep",
        {
          session: view.session_id,
          epoch,
          serial: view.serial,
          targets: rows.map(({ path, revision }) => ({ path, revision })),
        },
      );
      notify(
        result.conflicts.length
          ? tr("版本冲突，未处理 ") +
              result.conflicts.join("、") +
              tr("。请刷新核对。")
          : undo
            ? tr("已撤销")
            : tr("已保留"),
      );
    } catch {
      notify(tr("操作未确认，请刷新并核对文件当前版本。"));
    } finally {
      set(false);
    }
  }
  function buttons(rows: LinkFileChange[], all = false) {
    return (
      live.grant.review && (
        <div className="actions">
          <button
            disabled={
              busy ||
              !canKeep(rows) ||
              !reviewAllowed(live.grant, view, tasks, rows, false)
            }
            onClick={() => apply(rows, false)}
          >
            {all ? tr("全部保留") : tr("保留")}
          </button>
          <button
            disabled={
              busy ||
              !canUndo(rows) ||
              !reviewAllowed(live.grant, view, tasks, rows, true)
            }
            onClick={() => apply(rows, true)}
          >
            {all ? tr("全部撤销") : tr("撤销")}
          </button>
        </div>
      )
    );
  }
  if (!files.length && !note) return null;
  return (
    <section className="panel">
      <h2>
        {tr("会话改动 ·")} {files.length}
      </h2>
      {files.map((f) => {
        const root =
          roots.length === 1
            ? roots[0]
            : roots
                .filter((r) => f.path.startsWith(r + "/"))
                .sort((a, b) => b.length - a.length)[0];
        const path =
          root && f.path.startsWith(root + "/")
            ? f.path.slice(root.length + 1)
            : f.path;
        return (
          <article key={f.path + f.revision}>
            <strong>{f.path}</strong>
            <small>
              {f.kind === "added"
                ? tr("新增 · 撤销将删除文件")
                : f.kind === "deleted"
                  ? tr("已删除")
                  : tr("修改")}{" "}
              +{f.added_lines} −{f.removed_lines}
            </small>
            {root && f.revision && (
              <details>
                <summary>{tr("查看当前文件")}</summary>
                <FilePreview
                  client={live.client}
                  workspace={root}
                  path={path}
                  lazy
                />
              </details>
            )}
            {f.diff && (
              <details>
                <summary>{tr("查看差异")}</summary>
                <DiffViewer diff={f.diff} />
              </details>
            )}
            <p>{reviewNote(f, labels, pending)}</p>
            {buttons([f])}
          </article>
        );
      })}
      {files.length > 1 && buttons(files, true)}
      {note && (
        <p>
          {note} <button onClick={refresh}>{tr("刷新文件")}</button>
        </p>
      )}
    </section>
  );
}
