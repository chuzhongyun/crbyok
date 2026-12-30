import type { LinkSessionSummary } from "../bridge";
import { hashColor, initialChar } from "../utils/format";

export function SessionAvatar({ title, seed }: { title: string; seed: string }) {
  return (
    <div className="session-avatar" style={{ backgroundColor: hashColor(seed) }}>
      {initialChar(title)}
    </div>
  );
}

export function WorkspaceGridAvatar({
  workspaceName,
  sessions,
}: {
  workspaceName: string;
  sessions: LinkSessionSummary[];
}) {
  const tiles = sessions.slice(0, 9);
  if (tiles.length === 0) {
    return (
      <div className="ws-grid ws-grid-1">
        <span className="ws-tile" style={{ backgroundColor: hashColor(workspaceName) }}>
          {initialChar(workspaceName)}
        </span>
      </div>
    );
  }
  const cols = tiles.length <= 1 ? 1 : tiles.length <= 4 ? 2 : 3;
  return (
    <div className={`ws-grid ws-grid-${cols}`}>
      {tiles.map((s) => (
        <span
          key={s.session_id}
          className="ws-tile"
          style={{ backgroundColor: hashColor(s.session_id) }}
        >
          {initialChar(s.title)}
        </span>
      ))}
    </div>
  );
}
