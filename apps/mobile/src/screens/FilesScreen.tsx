import { useCallback, useEffect, useState } from "react";
import {
  mobileBridge,
  type ActiveConnectionStatus,
  type LinkFileEntry,
  type LinkGitDiff,
  type WorkspaceImageFile,
} from "../bridge";
import { CodeViewer } from "../components/CodeViewer";
import { HtmlPreviewModal } from "../components/HtmlPreviewModal";
import type { Strings } from "../i18n/strings";
import { formatFileSize, shortenHomePath, workspaceDisplayName } from "../utils/format";

const IMAGE_EXT_RE = /\.(png|jpe?g|gif|webp)$/i;
const HTML_EXT_RE = /\.(html?|svg)$/i;

interface FilesScreenProps {
  status: ActiveConnectionStatus;
  selectedClient: string;
  selectedClientLabel: string;
  selectedClientReady: boolean;
  selectedClientExposed: boolean;
  initialWorkspace: string | null;
  onClearInitialWorkspace: () => void;
  strings: Strings;
  onOpenComputerSheet: () => void;
  onError: (msg: string) => void;
}

export function FilesScreen({
  status,
  selectedClient,
  selectedClientLabel,
  selectedClientReady,
  selectedClientExposed,
  initialWorkspace,
  onClearInitialWorkspace,
  strings,
  onOpenComputerSheet,
  onError,
}: FilesScreenProps) {
  const [activeWs, setActiveWs] = useState<string | null>(null);
  const [subPath, setSubPath] = useState("");
  const [mode, setMode] = useState<"tree" | "diff">("tree");
  const [entries, setEntries] = useState<LinkFileEntry[]>([]);
  const [diff, setDiff] = useState<LinkGitDiff | null>(null);
  const [preview, setPreview] = useState<{ path: string; content: string; truncated: boolean } | null>(null);
  const [imagePreview, setImagePreview] = useState<WorkspaceImageFile | null>(null);
  const [htmlPreviewOpen, setHtmlPreviewOpen] = useState(false);
  const [searchQuery, setSearchQuery] = useState("");
  const [searchResults, setSearchResults] = useState<LinkFileEntry[] | null>(null);
  const [loading, setLoading] = useState(false);
  const [copied, setCopied] = useState(false);

  const loadWorkspace = useCallback(
    async (ws: string, path: string, loadDiff: boolean) => {
      setLoading(true);
      try {
        const list = await mobileBridge.listFiles(ws, path);
        setEntries(list);
        setSubPath(path);
        setPreview(null);
        setImagePreview(null);
        if (loadDiff) {
          const d = await mobileBridge.gitDiff(ws);
          setDiff(d);
        }
      } catch (e) {
        onError(String(e));
      } finally {
        setLoading(false);
      }
    },
    [onError],
  );

  useEffect(() => {
    if (initialWorkspace && status.connected) {
      setActiveWs(initialWorkspace);
      setMode("tree");
      void loadWorkspace(initialWorkspace, "", true);
      onClearInitialWorkspace();
    }
  }, [initialWorkspace, loadWorkspace, onClearInitialWorkspace, status.connected]);

  const openFile = async (filePath: string) => {
    if (!activeWs) return;
    setLoading(true);
    try {
      if (IMAGE_EXT_RE.test(filePath)) {
        const img = await mobileBridge.readImage(activeWs, filePath);
        setPreview(null);
        setImagePreview(img);
      } else {
        const file = await mobileBridge.readFile(activeWs, filePath);
        setImagePreview(null);
        setPreview(file);
      }
    } catch (e) {
      onError(String(e));
    } finally {
      setLoading(false);
    }
  };

  useEffect(() => {
    if (!activeWs || !searchQuery.trim()) {
      setSearchResults(null);
      return;
    }
    let cancelled = false;
    const timer = window.setTimeout(() => {
      void mobileBridge
        .searchFiles(activeWs, searchQuery.trim())
        .then((res) => {
          if (!cancelled) setSearchResults(res);
        })
        .catch(() => {
          if (!cancelled) setSearchResults([]);
        });
    }, 180);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [activeWs, searchQuery]);

  const workspaces = (status.state?.workspaces ?? []).filter(
    (ws) =>
      selectedClient === "all" || ws.clients.length === 0 || ws.clients.includes(selectedClient),
  );

  if (!activeWs) {
    return (
      <div className="screen">
        <header className="nav-bar">
          <span className="nav-spacer" />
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
                : strings.notConnected}
            </span>
            <svg viewBox="0 0 20 20" width="14" height="14" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
              <polyline points="5 8 10 13 15 8" />
            </svg>
          </button>
          <span className="nav-spacer" />
        </header>

        <div className="screen-scroll">
          {!status.connected ? (
            <div className="empty-state">
              <div className="empty-title">{strings.notConnected}</div>
              <div className="empty-desc">{strings.noConnectedHint}</div>
            </div>
          ) : !selectedClientExposed ? (
            <div className="empty-state">
              <div className="empty-title">
                {selectedClientLabel} · {strings.clientNotExposedTitle}
              </div>
              <div className="empty-desc">{strings.clientNotExposedHint}</div>
            </div>
          ) : workspaces.length === 0 ? (
            <div className="empty-state">
              <div className="empty-title">{strings.noWorkspaces}</div>
              <div className="empty-desc">{strings.noWorkspacesHint}</div>
            </div>
          ) : (
            <div className="folder-list">
              {workspaces.map((ws) => (
                <button
                  key={ws.path}
                  type="button"
                  className="folder-row"
                  onClick={() => {
                    setActiveWs(ws.path);
                    setMode("tree");
                    void loadWorkspace(ws.path, "", true);
                  }}
                >
                  <svg className="macos-folder-icon" viewBox="0 0 40 34" width="38" height="32" aria-hidden="true">
                    <defs>
                      <linearGradient id="macFolderGrad" x1="0" y1="0" x2="0" y2="1">
                        <stop offset="0%" stopColor="#77c3fb" />
                        <stop offset="100%" stopColor="#4aa3f0" />
                      </linearGradient>
                    </defs>
                    <path d="M3 6a3 3 0 0 1 3-3h9.5l3 3.5H34a3 3 0 0 1 3 3V12H3V6z" fill="#5fb4f6" />
                    <rect x="2" y="9" width="36" height="22" rx="3.5" fill="url(#macFolderGrad)" />
                  </svg>
                  <div className="folder-row-body">
                    <div className="folder-row-name">{ws.name}</div>
                    <div className="folder-row-path">{shortenHomePath(ws.path)}</div>
                  </div>
                  <span className="chevron">›</span>
                </button>
              ))}
            </div>
          )}
        </div>
      </div>
    );
  }

  const wsName = workspaceDisplayName(activeWs);

  if (imagePreview) {
    return (
      <div className="screen">
        <header className="nav-bar">
          <button type="button" className="nav-icon-btn" onClick={() => setImagePreview(null)}>
            <svg viewBox="0 0 24 24" width="23" height="23" fill="none" stroke="currentColor" strokeWidth="2.1" strokeLinecap="round" strokeLinejoin="round">
              <polyline points="15 18 9 12 15 6" />
            </svg>
          </button>
          <div className="nav-title-stack">
            <div className="nav-title">{imagePreview.path.split("/").pop()}</div>
            <div className="nav-subtitle">{formatFileSize(imagePreview.size_bytes)}</div>
          </div>
          <span className="nav-spacer" />
        </header>
        <div className="screen-scroll image-preview-scroll">
          {imagePreview.too_large || !imagePreview.data_b64 ? (
            <div className="empty-inline">{strings.imageTooLarge}</div>
          ) : (
            <div className="ws-image-stage">
              <img
                className="ws-image-el"
                src={`data:${imagePreview.mime_type};base64,${imagePreview.data_b64}`}
                alt={imagePreview.path}
              />
            </div>
          )}
        </div>
      </div>
    );
  }

  if (preview) {
    const copyPreview = async () => {
      try {
        await navigator.clipboard.writeText(preview.content);
        setCopied(true);
        window.setTimeout(() => setCopied(false), 1500);
      } catch {
        // Ignore
      }
    };
    return (
      <div className="screen">
        <header className="nav-bar">
          <button type="button" className="nav-icon-btn" onClick={() => setPreview(null)}>
            <svg viewBox="0 0 24 24" width="23" height="23" fill="none" stroke="currentColor" strokeWidth="2.1" strokeLinecap="round" strokeLinejoin="round">
              <polyline points="15 18 9 12 15 6" />
            </svg>
          </button>
          <div className="nav-title-stack">
            <div className="nav-title">{preview.path.split("/").pop()}</div>
            <div className="nav-subtitle">{preview.path}</div>
          </div>
          <div className="nav-right-group">
            {HTML_EXT_RE.test(preview.path) && (
              <button
                type="button"
                className="mini-btn is-accent"
                onClick={() => setHtmlPreviewOpen(true)}
              >
                {strings.previewHtml}
              </button>
            )}
            <button type="button" className="icon-text-btn" onClick={() => void copyPreview()}>
              {copied ? strings.copied : strings.copy}
            </button>
          </div>
        </header>
        <div className="screen-scroll">
          {preview.truncated && <div className="muted-banner">{strings.truncatedHint}</div>}
          <CodeViewer content={preview.content} strings={strings} />
        </div>
        <HtmlPreviewModal
          open={htmlPreviewOpen}
          path={preview.path}
          html={preview.content}
          strings={strings}
          onClose={() => setHtmlPreviewOpen(false)}
        />
      </div>
    );
  }

  const parentPath = subPath.includes("/") ? subPath.split("/").slice(0, -1).join("/") : "";

  return (
    <div className="screen">
      <header className="nav-bar">
        <button
          type="button"
          className="nav-icon-btn"
          onClick={() => {
            if (mode === "tree" && subPath) {
              void loadWorkspace(activeWs, parentPath, false);
            } else {
              setActiveWs(null);
              setSubPath("");
              setPreview(null);
            }
          }}
        >
          <svg viewBox="0 0 24 24" width="23" height="23" fill="none" stroke="currentColor" strokeWidth="2.1" strokeLinecap="round" strokeLinejoin="round">
            <polyline points="15 18 9 12 15 6" />
          </svg>
        </button>

        <div className="nav-title-stack">
          <div className="nav-title">{wsName}</div>
          <div className="nav-subtitle">{subPath || shortenHomePath(activeWs)}</div>
        </div>

        <span className="nav-spacer" />
      </header>

      <div className="segmented-wrap">
        <div className="segmented">
          <button
            type="button"
            className={mode === "tree" ? "is-active" : ""}
            onClick={() => setMode("tree")}
          >
            {strings.tabFileTree}
          </button>
          <button
            type="button"
            className={mode === "diff" ? "is-active" : ""}
            onClick={() => {
              setMode("diff");
              if (!diff) void loadWorkspace(activeWs, subPath, true);
            }}
          >
            {strings.tabGitDiff}
            {diff && diff.status_lines.length > 0 ? ` (${diff.status_lines.length})` : ""}
          </button>
        </div>
      </div>

      <div className="screen-scroll">
        {loading && <div className="empty-inline">…</div>}

        {mode === "tree" ? (
          <div className="file-list">
            <div className="file-search-bar">
              <input
                type="search"
                className="file-search-input"
                value={searchQuery}
                onChange={(e) => setSearchQuery(e.target.value)}
                placeholder={strings.searchFilesPlaceholder}
              />
              {searchQuery && (
                <button
                  type="button"
                  className="search-clear"
                  onClick={() => setSearchQuery("")}
                >
                  ×
                </button>
              )}
            </div>
            {(searchResults ?? entries).length === 0 && !loading ? (
              <div className="empty-inline">{strings.emptyDir}</div>
            ) : (
              (searchResults ?? entries).map((entry) => (
                <button
                  key={entry.path}
                  type="button"
                  className="file-row"
                  onClick={() =>
                    entry.is_dir
                      ? void loadWorkspace(activeWs, entry.path, false)
                      : void openFile(entry.path)
                  }
                >
                  <span className="file-glyph">
                    {entry.is_dir ? "📁" : IMAGE_EXT_RE.test(entry.name) ? "🖼" : "📄"}
                  </span>
                  <span className="file-name">
                    {searchResults ? entry.path : entry.name}
                  </span>
                  <span className="file-meta">
                    {entry.is_dir ? "›" : formatFileSize(entry.size_bytes)}
                  </span>
                </button>
              ))
            )}
          </div>
        ) : (
          <div className="diff-shell">
            {diff && (
              <div className="diff-branch">
                Branch: <strong>{diff.branch || "HEAD"}</strong>
              </div>
            )}
            {!diff || (!diff.diff.trim() && diff.status_lines.length === 0) ? (
              <div className="empty-inline">{strings.noDiff}</div>
            ) : (
              <>
                {diff.status_lines.length > 0 && (
                  <div className="diff-status-list">
                    {diff.status_lines.map((line, i) => (
                      <div key={i} className="diff-status-line">
                        {line}
                      </div>
                    ))}
                  </div>
                )}
                {diff.diff && (
                  <div className="diff-code">
                    {diff.diff.split("\n").map((line, i) => {
                      const cls = line.startsWith("+") && !line.startsWith("+++")
                        ? "diff-add"
                        : line.startsWith("-") && !line.startsWith("---")
                          ? "diff-del"
                          : line.startsWith("@@")
                            ? "diff-hunk"
                            : "diff-ctx";
                      return (
                        <div key={i} className={cls}>
                          {line || " "}
                        </div>
                      );
                    })}
                  </div>
                )}
              </>
            )}
          </div>
        )}
      </div>
    </div>
  );
}
