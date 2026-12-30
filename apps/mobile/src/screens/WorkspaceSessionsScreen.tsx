import type { LinkSessionSummary } from "../bridge";
import { SessionAvatar } from "../components/WorkspaceAvatar";
import type { EffectiveLang, Strings } from "../i18n/strings";
import { formatShortDate } from "../utils/format";

interface WorkspaceSessionsScreenProps {
  workspaceName: string;
  workspacePath: string | null;
  computerName: string;
  sessions: LinkSessionSummary[];
  lang: EffectiveLang;
  strings: Strings;
  busy: boolean;
  onBack: () => void;
  onOpenChat: (session: LinkSessionSummary) => void;
  onCreateChat: (workspace?: string) => void;
}

export function WorkspaceSessionsScreen({
  workspaceName,
  workspacePath,
  computerName,
  sessions,
  lang,
  strings,
  busy,
  onBack,
  onOpenChat,
  onCreateChat,
}: WorkspaceSessionsScreenProps) {
  return (
    <div className="screen">
      <header className="nav-bar">
        <button type="button" className="nav-icon-btn" onClick={onBack} aria-label="Back">
          <svg
            viewBox="0 0 24 24"
            width="23"
            height="23"
            fill="none"
            stroke="currentColor"
            strokeWidth="2.1"
            strokeLinecap="round"
            strokeLinejoin="round"
          >
            <polyline points="15 18 9 12 15 6" />
          </svg>
        </button>

        <div className="nav-title-stack">
          <div className="nav-title">
            {workspaceName} ({sessions.length})
          </div>
          <div className="nav-subtitle">{computerName}</div>
        </div>

        <button
          type="button"
          className="nav-icon-btn"
          disabled={busy}
          aria-label={strings.newChat}
          onClick={() => onCreateChat(workspacePath ?? undefined)}
        >
          <svg
            viewBox="0 0 24 24"
            width="21"
            height="21"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.9"
            strokeLinecap="round"
            strokeLinejoin="round"
          >
            <path d="M12 20h9" />
            <path d="M16.5 3.5a2.121 2.121 0 1 1 3 3L7 19l-4 1 1-4L16.5 3.5z" />
          </svg>
        </button>
      </header>

      <div className="screen-scroll">
        {sessions.length === 0 ? (
          <div className="empty-state">
            <div className="empty-title">{strings.noSessionsTitle}</div>
            <button
              type="button"
              className="primary-btn"
              disabled={busy}
              onClick={() => onCreateChat(workspacePath ?? undefined)}
            >
              + {strings.newChat}
            </button>
          </div>
        ) : (
          <div className="conv-list">
            {sessions.map((s) => {
              const isFailed = s.last_outcome === "failed";
              let statusLabel = strings.statusDone;
              if (s.state === "running") statusLabel = strings.statusRunning;
              else if (s.state === "awaiting_input") statusLabel = strings.statusAwaiting;
              else if (isFailed) statusLabel = strings.statusFailedTag;
              else if (s.last_outcome === "interrupted") statusLabel = strings.statusInterrupted;

              const subtitle = s.tasks?.length
                ? strings.taskTitle + " " + s.tasks.length + " · " + s.tasks[0].label
                : s.preview?.trim() || statusLabel;

              return (
                <button
                  key={s.session_id}
                  type="button"
                  className="conv-row"
                  onClick={() => onOpenChat(s)}
                >
                  <SessionAvatar title={s.title} seed={s.session_id} />
                  <div className="conv-row-body">
                    <div className="conv-row-top">
                      <span className="conv-row-title">
                        {s.pinned ? strings.pinned + " · " : ""}
                        {s.title}
                      </span>
                      <span className="conv-row-date">{formatShortDate(s.updated_at_ms, lang)}</span>
                    </div>
                    <div className="conv-row-sub">
                      {isFailed && s.preview && !s.tasks?.length ? (
                        <>
                          <span className="tag-err">{strings.statusFailedTag} </span>
                          <span>{s.preview}</span>
                        </>
                      ) : (
                        <span className={isFailed ? "tag-err" : ""}>{subtitle}</span>
                      )}
                    </div>
                  </div>
                </button>
              );
            })}
          </div>
        )}
      </div>
    </div>
  );
}
