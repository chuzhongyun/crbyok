import { tr } from "../i18n";
import { useEffect, useState } from "react";
import type { LinkFileEntry, LinkGitDiff } from "@crbyok/remote-ui";
import type { Client } from "../connection/client";
import { DiffViewer } from "./DiffViewer";
import { FilePreview } from "./FilePreview";
export function FileExplorer({
  client,
  workspace,
  reference,
}: {
  client: Client;
  workspace: string;
  reference?: (path: string) => void;
}) {
  const [path, setPath] = useState(""),
    [query, setQuery] = useState(""),
    [file, pick] = useState(""),
    [error, report] = useState("");
  const [entries, set] = useState<LinkFileEntry[]>([]);
  const [git, show] = useState<LinkGitDiff>();
  const [diff, toggle] = useState(false);
  useEffect(() => {
    let current = true;
    report("");
    show(undefined);
    set([]);
    const load = async () => {
      if (diff) {
        const result = await client.request<LinkGitDiff>("diff", {
          workspace,
          path: file,
        });
        if (current) show(result);
      } else {
        const result = await client.request<{ entries: LinkFileEntry[] }>(
          query ? "searchFiles" : "files",
          { workspace, query, path },
        );
        if (current) set(result.entries);
      }
    };
    const timer = setTimeout(
      () =>
        void load().catch(() => {
          if (current)
            report(
              diff
                ? tr("无法读取 Git 差异，请确认这是 Git 项目。")
                : tr("无法读取目录"),
            );
        }),
      query ? 250 : 0,
    );
    return () => {
      current = false;
      clearTimeout(timer);
    };
  }, [client, workspace, path, query, diff, file]);
  function directory(next: string) {
    setPath(next);
    pick("");
    setQuery("");
    toggle(false);
  }
  return (
    <section className="panel">
      <h2>{tr("项目文件")}</h2>
      <small>
        {workspace}/{path}
      </small>
      <div className="actions">
        {path && (
          <button
            onClick={() => directory(path.split("/").slice(0, -1).join("/"))}
          >
            {tr("上级目录")}
          </button>
        )}
        {file && (
          <button
            onClick={() => {
              pick("");
              toggle(false);
            }}
          >
            {tr("返回目录")}
          </button>
        )}
        <button onClick={() => toggle(!diff)}>
          {diff ? tr("退出差异") : tr("Git 差异")}
        </button>
      </div>
      {error && <p>{error}</p>}
      {diff ? (
        git && (
          <>
            <strong>{git.branch}</strong>
            <pre>{git.status_lines.join("\n")}</pre>
            <DiffViewer diff={git.diff} />
            {git.truncated && <p>{tr("仅显示部分差异")}</p>}
          </>
        )
      ) : file ? (
        <>
          <strong>{file}</strong>
          {reference && (
            <button onClick={() => reference(file)}>{tr("引用此文件")}</button>
          )}
          <FilePreview
            key={file}
            client={client}
            workspace={workspace}
            path={file}
          />
        </>
      ) : (
        <>
          <input
            type="search"
            value={query}
            placeholder={tr("搜索项目文件")}
            aria-label={tr("搜索项目文件")}
            onChange={(e) => setQuery(e.target.value)}
          />
          <nav>
            {entries.map((entry) => (
              <button
                key={entry.path}
                onClick={() =>
                  entry.is_dir ? directory(entry.path) : pick(entry.path)
                }
              >
                {entry.is_dir ? "▸ " : ""}
                {query ? entry.path : entry.name}
              </button>
            ))}
          </nav>
        </>
      )}
    </section>
  );
}
