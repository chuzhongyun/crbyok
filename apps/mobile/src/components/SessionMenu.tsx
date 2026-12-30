import { useEffect, useState } from "react";
import type { LinkSessionSummary } from "../bridge";
import type { Strings } from "../i18n/strings";
import type { ChatLibrary } from "../state/library";

export type Change = "title" | "pinned" | "archived";
export type Organize = (change: Change, value: string | boolean) => Promise<boolean>;
export function SessionMenu({
  session: s,
  strings: t,
  library,
  queued,
  busy,
  organize,
}: {
  session: LinkSessionSummary;
  strings: Strings;
  library: ChatLibrary;
  queued: boolean;
  busy: boolean;
  organize: Organize;
}) {
  const [title, setTitle] = useState<string>();
  const [original, setOriginal] = useState(s.title);
  const stale = title !== undefined && original !== s.title;
  const [confirm, setConfirm] = useState(false);
  const [waiting, setWaiting] = useState<{ field: Change; previous: string | boolean }>();
  const pending = waiting && (s[waiting.field] ?? false) === waiting.previous;
  // A fresh desktop value settles the request, even if another edit won.
  useEffect(() => {
    if (waiting && !pending) setWaiting(undefined);
  }, [waiting, pending]);
  const blocked = queued || s.state !== "idle" || !!s.pending_approvals || !!s.tasks?.length;
  const favorite = library.favorites.includes(s.session_id);
  const submit = async (field: Change, value: boolean | string) => {
    if (busy || pending || (field === "title" && stale)) return;
    if (await organize(field, value)) {
      setWaiting({ field, previous: s[field] ?? false });
      setTitle(undefined);
      setConfirm(false);
    }
  };
  return (
    <div className="session-menu">
      <button
        type="button"
        className="sheet-row sheet-row-btn"
        onClick={() => library.update(s.session_id, "favorites")}
      >
        {favorite ? t.unfavorite : t.favorite}
      </button>
      {stale && (
        <p className="muted-sm" role="status">
          {t.staleTitle}
        </p>
      )}
      {title !== undefined ? (
        <form
          className="session-rename"
          onSubmit={(e) => {
            e.preventDefault();
            void submit("title", title.trim());
          }}
        >
          <input
            autoFocus
            aria-label={t.renameChat}
            maxLength={120}
            value={title}
            onChange={(e) => setTitle(e.target.value)}
          />
          <button type="button" className="mini-btn" onClick={() => setTitle(undefined)}>
            {t.cancel}
          </button>
          <button
            className="mini-btn"
            disabled={busy || stale || !title.trim() || title.trim() === s.title}
          >
            {t.done}
          </button>
        </form>
      ) : (
        <button
          className="sheet-row sheet-row-btn"
          disabled={busy || pending || confirm}
          onClick={() => {
            setOriginal(s.title);
            setTitle(s.title);
          }}
        >
          {t.renameChat}
        </button>
      )}
      <button
        className="sheet-row sheet-row-btn"
        disabled={busy || pending || confirm || title !== undefined}
        onClick={() => void submit("pinned", !s.pinned)}
      >
        {s.pinned ? t.unpinChat : t.pinChat}
      </button>
      {confirm ? (
        <div className="session-confirm">
          <span>{t.archiveConfirm}</span>
          <button className="mini-btn" onClick={() => setConfirm(false)}>
            {t.cancel}
          </button>
          <button
            className="mini-btn is-danger"
            disabled={busy || blocked || s.archived}
            onClick={() => void submit("archived", true)}
          >
            {t.archiveChat}
          </button>
        </div>
      ) : (
        <button
          className="sheet-row sheet-row-btn"
          disabled={busy || pending || title !== undefined || (!s.archived && blocked)}
          onClick={() => (s.archived ? void submit("archived", false) : setConfirm(true))}
        >
          {s.archived ? t.restoreChat : t.archiveChat}
        </button>
      )}
      {pending ? (
        <p className="muted-sm" role="status">
          {t.waitingMark}
        </p>
      ) : (
        blocked && !s.archived && <p className="muted-sm">{t.archiveBlocked}</p>
      )}
    </div>
  );
}
