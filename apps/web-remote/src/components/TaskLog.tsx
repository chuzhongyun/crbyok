import { useLayoutEffect, useRef, useState } from "react";
import { tr } from "../i18n";
export function TaskLog({ tail }: { tail: string }) {
  const [query, search] = useState("");
  const [follow, setFollow] = useState(true);
  const [message, note] = useState("");
  const pre = useRef<HTMLPreElement>(null);
  const lines = tail.split("\n");
  const matches = query
    ? lines.filter((line) => line.toLowerCase().includes(query.toLowerCase()))
    : lines;
  useLayoutEffect(() => {
    const el = pre.current;
    if (el && follow && !query) el.scrollTop = el.scrollHeight;
    note("");
  }, [tail, follow, query]);
  return (
    <div className="task-log">
      <input
        type="search"
        aria-label={tr("搜索当前输出")}
        placeholder={tr("搜索当前输出")}
        value={query}
        onChange={(e) => search(e.target.value)}
      />
      <pre ref={pre}>
        {matches.length ? matches.join("\n") : tr("没有匹配的输出")}
      </pre>
      <div className="actions">
        <button disabled={!!query} onClick={() => setFollow(!follow)}>
          {follow ? tr("暂停滚动") : tr("跟随输出")}
        </button>
        <button
          disabled={!tail}
          onClick={async () => {
            try {
              await navigator.clipboard.writeText(tail);
              note(tr("已复制"));
            } catch {
              note(tr("无法复制，请手动选择"));
            }
          }}
        >
          {tr("复制当前片段")}
        </button>
      </div>
      {message && <small aria-live="polite">{message}</small>}
    </div>
  );
}
