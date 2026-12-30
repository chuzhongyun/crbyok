import { useMemo, useState } from "react";
import type {
  ActiveConnectionStatus,
  LinkSessionSummary,
  LinkWorkspace,
  PairedComputer,
} from "../bridge";
import { WorkspaceGridAvatar } from "../components/WorkspaceAvatar";
import type { EffectiveLang, Strings } from "../i18n/strings";
import { formatShortDate, workspaceDisplayName } from "../utils/format";

import type { ChatLibrary } from "../state/library";
export type SessionFilter =
  | "favorites"
  | "pinned"
  | "archived"
  | "recent"
  | "all"
  | "running"
  | "awaiting"
  | "failed";

export interface WorkspaceGroup {
  key: string;
  path: string | null;
  name: string;
  sessions: LinkSessionSummary[];
  latestMs: number;
}

interface ConversationsScreenProps {
  library: ChatLibrary;
  dialError: string;
  syncing: boolean;
  syncedMs?: number;
  onOpenChat: (id: string) => void;
  status: ActiveConnectionStatus;
  computers: PairedComputer[];
  selectedClient: string;
  selectedClientLabel: string;
  selectedClientReady: boolean;
  selectedClientExposed: boolean;
  reconnecting: boolean;
  offlineMode: boolean;
  lang: EffectiveLang;
  strings: Strings;
  busy: boolean;
  onOpenComputerSheet: () => void;
  onOpenWorkspaceSessions: (group: WorkspaceGroup) => void;
  onCreateChat: (workspace?: string) => void;
  onConnectComputer: (deviceId: string) => void;
  onReconnectNow: () => void;
  onLaunchCursor: () => Promise<void>;
  onGoPair: () => void;
}

export function ConversationsScreen({
  library,
  syncing,
  syncedMs,
  onOpenChat,
  dialError,
  status,
  computers,
  selectedClient,
  selectedClientLabel,
  selectedClientReady,
  selectedClientExposed,
  reconnecting,
  offlineMode,
  lang,
  strings,
  busy,
  onOpenComputerSheet,
  onOpenWorkspaceSessions,
  onCreateChat,
  onConnectComputer,
  onReconnectNow,
  onLaunchCursor,
  onGoPair,
}: ConversationsScreenProps) {
  const [search, setSearch] = useState("");
  const [filter, setFilter] = useState<SessionFilter>("all");
  const [showFilters, setShowFilters] = useState(false);
  const [showNewSheet, setShowNewSheet] = useState(false);
  const [launching, setLaunching] = useState(false);

  const cursor = status.state?.clients.find((c) => c.id === "cursor");
  const waiting =
    status.connected && selectedClientExposed && !cursor?.connected && cursor?.process_running;
  const canOfferLaunchCursor =
    !waiting &&
    status.connected &&
    selectedClientExposed &&
    !selectedClientReady &&
    !syncing &&
    (selectedClient === "cursor" || selectedClient === "all");

  const handleLaunchCursor = async () => {
    setLaunching(true);
    try {
      await onLaunchCursor();
    } finally {
      window.setTimeout(() => setLaunching(false), 3000);
    }
  };

  const workspaces: LinkWorkspace[] = useMemo(() => {
    const raw = status.state?.workspaces ?? [];
    if (selectedClient === "all") return raw;
    return raw.filter((ws) => ws.clients.length === 0 || ws.clients.includes(selectedClient));
  }, [selectedClient, status.state?.workspaces]);

  const allSessions: LinkSessionSummary[] = useMemo(() => {
    const raw = status.state?.sessions ?? [];
    if (selectedClient === "all") return raw;
    return raw.filter((s) => s.client === selectedClient);
  }, [selectedClient, status.state?.sessions]);

  const groups = useMemo<WorkspaceGroup[]>(() => {
    const q = search.trim().toLowerCase();
    const map = new Map<string, WorkspaceGroup>();

    for (const ws of workspaces) {
      map.set(ws.path, {
        key: ws.path,
        path: ws.path,
        name: ws.name || workspaceDisplayName(ws.path),
        sessions: [],
        latestMs: 0,
      });
    }

    for (const s of allSessions) {
      if (
        filter === "archived" ? !s.archived : s.archived && filter !== "awaiting" && filter !== "running"
      )
        continue;
      if (filter === "favorites" && !library.favorites.includes(s.session_id)) continue;
      if (filter === "pinned" && !s.pinned) continue;
      if (filter === "recent" && !library.recent.includes(s.session_id)) continue;
      if (filter === "running" && s.state !== "running" && !s.tasks?.length) continue;
      if (filter === "awaiting" && s.state !== "awaiting_input" && !s.pending_approvals) continue;
      if (filter === "failed" && s.last_outcome !== "failed") continue;

      if (
        q &&
        ![s.workspace_path, ...(s.workspace_paths ?? []), s.title, s.preview].some((v) =>
          v?.toLowerCase().includes(q),
        )
      )
        continue;
      const paths = s.workspace_paths?.length ? s.workspace_paths : [s.workspace_path || "__other__"];
      for (const wsKey of new Set(paths)) {
        const group =
          map.get(wsKey) ??
          ({
            key: wsKey,
            path: wsKey === "__other__" ? null : wsKey,
            name: wsKey === "__other__" ? strings.otherWorkspace : workspaceDisplayName(wsKey),
            sessions: [],
            latestMs: 0,
          } as WorkspaceGroup);
        group.sessions.push(s);
        group.latestMs = Math.max(group.latestMs, s.updated_at_ms);
        map.set(wsKey, group);
      }
    }

    const list = Array.from(map.values()).filter((g) => g.sessions.length || (!q && filter === "all"));

    for (const g of list) {
      g.sessions.sort(
        (a, b) => Number(!!b.pinned) - Number(!!a.pinned) || b.updated_at_ms - a.updated_at_ms,
      );
    }

    list.sort((a, b) => {
      if (b.latestMs !== a.latestMs) return b.latestMs - a.latestMs;
      return a.name.localeCompare(b.name);
    });

    return list;
  }, [
    allSessions,
    filter,
    search,
    strings.otherWorkspace,
    workspaces,
    library.favorites,
    library.recent,
  ]);

  const filtering = filter !== "all" || Boolean(search.trim());
  const direct = [...new Set(groups.flatMap((g) => g.sessions))]
    .filter(
      (s) =>
        filtering ||
        s.pending_approvals > 0 ||
        s.state === "awaiting_input" ||
        s.pinned ||
        !!s.tasks?.length,
    )
    .sort((a, b) =>
      filter === "recent"
        ? library.recent.indexOf(a.session_id) - library.recent.indexOf(b.session_id)
        : Number(!!b.pending_approvals) - Number(!!a.pending_approvals) ||
          Number(!!b.pinned) - Number(!!a.pinned) ||
          b.updated_at_ms - a.updated_at_ms,
    );
  const handleNewChatTap = () => {
    if (workspaces.length <= 1) {
      onCreateChat(workspaces[0]?.path);
    } else {
      setShowNewSheet(true);
    }
  };

  return (
    <div className="screen">
      <header className="nav-bar">
        <button
          type="button"
          className={`nav-icon-btn ${filter !== "all" || showFilters ? "is-accent" : ""}`}
          aria-label="Filter"
          onClick={() => setShowFilters((v) => !v)}
        >
          <svg
            viewBox="0 0 24 24"
            width="21"
            height="21"
            fill="none"
            stroke="currentColor"
            strokeWidth="2"
            strokeLinecap="round"
          >
            <line x1="4" y1="7" x2="20" y2="7" />
            <line x1="7" y1="12" x2="17" y2="12" />
            <line x1="10" y1="17" x2="14" y2="17" />
          </svg>
        </button>

        <button type="button" className="computer-pill" onClick={onOpenComputerSheet}>
          <span
            className={`dot ${
              status.connected && selectedClientReady
                ? "dot-online"
                : status.connected
                  ? "dot-warn"
                  : "dot-offline"
            }`}
          />
          <span className="computer-pill-name">
            {status.connected
              ? `${status.name || "Desktop"} · ${selectedClientLabel}`
              : (status.name || computers[0]?.name || strings.notConnected) + " · " + strings.offline}
          </span>
          <svg
            viewBox="0 0 20 20"
            width="14"
            height="14"
            fill="none"
            stroke="currentColor"
            strokeWidth="2"
            strokeLinecap="round"
            strokeLinejoin="round"
          >
            <polyline points="5 8 10 13 15 8" />
          </svg>
        </button>

        <button
          type="button"
          className="nav-icon-btn"
          aria-label={strings.newChat}
          disabled={!status.connected || !selectedClientExposed || !selectedClientReady || busy}
          onClick={handleNewChatTap}
        >
          <svg
            viewBox="0 0 24 24"
            width="22"
            height="22"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.9"
            strokeLinecap="round"
          >
            <circle cx="12" cy="12" r="9.2" />
            <line x1="12" y1="8" x2="12" y2="16" />
            <line x1="8" y1="12" x2="16" y2="12" />
          </svg>
        </button>
      </header>

      {waiting && (
        <div className="conn-banner">
          <span>
            {strings.cursorOffline}
            {cursor.last_disconnect_ms
              ? " · " +
                strings.lastDisconnect +
                " " +
                new Date(cursor.last_disconnect_ms).toLocaleString()
              : ""}
          </span>
        </div>
      )}
      {syncing && status.connected && <div className="conn-banner">{strings.syncing}</div>}
      {(reconnecting || offlineMode) && (
        <div className={`conn-banner ${offlineMode && !reconnecting ? "is-offline" : ""}`}>
          <span className="conn-banner-text">
            {reconnecting ? strings.reconnectingBanner : strings.offlineCacheBanner}
            {dialError && " · " + (/DDNS/i.test(dialError) ? strings.dnsFailed : dialError)}
            {syncedMs ? ` · ${strings.cacheTime} ${new Date(syncedMs).toLocaleString()}` : ""}
          </span>
          <button type="button" className="conn-banner-btn" disabled={busy} onClick={onReconnectNow}>
            {strings.retryNow}
          </button>
        </div>
      )}

      {canOfferLaunchCursor && groups.length > 0 && (
        <div className="launch-cursor-banner">
          <span className="launch-cursor-text">
            {launching ? strings.launchingCursor : strings.waitingCursor}
          </span>
          <button
            type="button"
            className="conn-banner-btn"
            disabled={busy || launching}
            onClick={() => void handleLaunchCursor()}
          >
            {strings.launchCursorBtn}
          </button>
        </div>
      )}

      <div className="screen-scroll">
        <div className="search-wrap">
          <div className="search-box">
            <svg
              viewBox="0 0 20 20"
              width="15"
              height="15"
              fill="none"
              stroke="currentColor"
              strokeWidth="2"
              strokeLinecap="round"
            >
              <circle cx="9" cy="9" r="6" />
              <line x1="13.5" y1="13.5" x2="17" y2="17" />
            </svg>
            <input
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              placeholder={strings.searchPlaceholder}
            />
            {search && (
              <button type="button" className="search-clear" onClick={() => setSearch("")}>
                ×
              </button>
            )}
          </div>
        </div>

        {showFilters && (
          <div className="filter-bar">
            {(
              [
                ["all", strings.filterAll],
                ["running", strings.filterRunning],
                ["awaiting", strings.filterAwaiting],
                ["failed", strings.filterFailed],
                ["favorites", strings.favorites],
                ["recent", strings.recent],
                ["pinned", strings.pinned],
                ["archived", strings.archived],
              ] as const
            ).map(([key, label]) => (
              <button
                key={key}
                type="button"
                className={`filter-chip ${filter === key ? "is-active" : ""}`}
                onClick={() => setFilter(key)}
              >
                {label}
              </button>
            ))}
          </div>
        )}

        {filtering && !direct.length ? (
          <p className="empty-state">{strings.noMatch}</p>
        ) : !status.connected && groups.length === 0 ? (
          <div className="empty-state">
            <div className="empty-title">{strings.notConnected}</div>
            <div className="empty-desc">{strings.noConnectedHint}</div>
            {computers.length > 0 ? (
              <div className="empty-actions">
                {computers.map((pc) => (
                  <button
                    key={pc.device_id}
                    type="button"
                    className="primary-btn"
                    disabled={busy}
                    onClick={() => onConnectComputer(pc.device_id)}
                  >
                    {strings.connect} · {pc.name}
                  </button>
                ))}
              </div>
            ) : (
              <button type="button" className="primary-btn" onClick={onGoPair}>
                {strings.goPair}
              </button>
            )}
          </div>
        ) : status.connected && !selectedClientExposed ? (
          <div className="empty-state">
            <div className="empty-title">
              {selectedClientLabel} · {strings.clientNotExposedTitle}
            </div>
            <div className="empty-desc">{strings.clientNotExposedHint}</div>
            <button type="button" className="secondary-btn" onClick={onOpenComputerSheet}>
              {strings.connectedClient}
            </button>
          </div>
        ) : groups.length === 0 ? (
          <div className="empty-state">
            <div className="empty-title">
              {syncing
                ? strings.syncing
                : selectedClientReady
                  ? strings.noSessionsTitle
                  : strings.waitingCursor}
            </div>
            <div className="empty-desc">
              {syncing
                ? null
                : selectedClientReady
                  ? strings.noSessionsHint
                  : launching
                    ? strings.launchingCursor
                    : strings.waitingCursor}
            </div>
            {canOfferLaunchCursor && (
              <button
                type="button"
                className="primary-btn"
                disabled={busy || launching}
                onClick={() => void handleLaunchCursor()}
              >
                {strings.launchCursorBtn}
              </button>
            )}
          </div>
        ) : (
          <div className="conv-list">
            {direct.map((s) => (
              <button
                type="button"
                className="conv-row"
                key={s.session_id}
                onClick={() => onOpenChat(s.session_id)}
              >
                <div className="conv-row-body">
                  <div className="conv-row-top">
                    <span className="conv-row-title">{s.title}</span>
                    <span className="conv-row-date">{formatShortDate(s.updated_at_ms, lang)}</span>
                  </div>
                  <div className="conv-row-sub">
                    {(s.pending_approvals > 0 || s.state === "awaiting_input") && (
                      <span className="tag-warn">{strings.statusAwaiting} · </span>
                    )}
                    {!!s.tasks?.length && (
                      <span className="tag-run">
                        {strings.taskTitle} {s.tasks.length} ·{" "}
                      </span>
                    )}
                    {s.pinned && <span>{strings.pinned} · </span>}
                    {library.favorites.includes(s.session_id) && <span>★ </span>}
                    {s.workspace_paths && s.workspace_paths.length > 1
                      ? s.workspace_paths
                          .map((r) =>
                            s.workspace_paths!.some(
                              (other) =>
                                other !== r && workspaceDisplayName(other) === workspaceDisplayName(r),
                            )
                              ? r
                              : workspaceDisplayName(r),
                          )
                          .join(" + ")
                      : s.workspace_path
                        ? workspaceDisplayName(s.workspace_path)
                        : strings.otherWorkspace}
                  </div>
                </div>
              </button>
            ))}
            {!filtering &&
              groups.map((group) => {
                const latest = group.sessions[0];
                const isFailed = latest?.last_outcome === "failed";
                const isAwaiting = latest?.state === "awaiting_input";
                const isRunning = latest?.state === "running" || !!latest?.tasks?.length;
                const previewText = latest
                  ? latest.preview
                    ? `${latest.title}：${latest.preview}`
                    : latest.title
                  : strings.noSessionsTitle;

                return (
                  <button
                    key={group.key}
                    type="button"
                    className="conv-row"
                    onClick={() => onOpenWorkspaceSessions(group)}
                  >
                    <WorkspaceGridAvatar workspaceName={group.name} sessions={group.sessions} />
                    <div className="conv-row-body">
                      <div className="conv-row-top">
                        <span className="conv-row-title">
                          {groups.some((g) => g.name === group.name && g.path !== group.path)
                            ? (group.path ?? group.name)
                            : group.name}
                          {group.sessions.length > 0 && (
                            <span className="conv-count"> ({group.sessions.length})</span>
                          )}
                        </span>
                        <span className="conv-row-date">{formatShortDate(group.latestMs, lang)}</span>
                      </div>
                      <div className="conv-row-sub">
                        {isFailed && <span className="tag-err">{strings.statusFailedTag} </span>}
                        {isAwaiting && <span className="tag-warn">[{strings.statusAwaiting}] </span>}
                        {isRunning && <span className="tag-run">[{strings.statusRunning}] </span>}
                        <span>{previewText}</span>
                      </div>
                    </div>
                  </button>
                );
              })}
          </div>
        )}
      </div>

      {showNewSheet && (
        <div className="sheet-backdrop" onClick={() => setShowNewSheet(false)}>
          <div className="sheet" onClick={(e) => e.stopPropagation()}>
            <div className="sheet-handle" />
            <div className="sheet-header">
              <strong>{strings.chooseWorkspace}</strong>
              <button type="button" className="icon-text-btn" onClick={() => setShowNewSheet(false)}>
                {strings.cancel}
              </button>
            </div>
            <div className="sheet-list">
              {workspaces.map((ws) => (
                <button
                  key={ws.path}
                  type="button"
                  className="sheet-row sheet-row-btn"
                  onClick={() => {
                    setShowNewSheet(false);
                    onCreateChat(ws.path);
                  }}
                >
                  <div className="sheet-row-main">
                    <div className="sheet-row-title">{ws.name}</div>
                    <div className="muted-sm">{ws.path}</div>
                  </div>
                  <span className="chevron">›</span>
                </button>
              ))}
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
