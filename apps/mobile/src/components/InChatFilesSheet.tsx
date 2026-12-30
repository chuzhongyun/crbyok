import { canKeep, canUndo, describeUndo, reviewNote } from "@crbyok/remote-ui";
import { useCallback, useEffect, useState, useRef } from "react";
import {
  mobileBridge,
  type LinkFileChange,
  type LinkFileEntry,
  type LinkGitDiff,
  type WorkspaceImageFile,
} from "../bridge";
import type { Strings } from "../i18n/strings";
import { formatFileSize, workspaceDisplayName } from "../utils/format";
import { CodeViewer } from "./CodeViewer";
import { DiffLinesView } from "@crbyok/remote-ui";
import { HtmlPreviewModal } from "./HtmlPreviewModal";

const IMAGE_EXT_RE = /\.(png|jpe?g|gif|webp)$/i;
const HTML_EXT_RE = /\.(html?|svg)$/i;

interface InChatFilesSheetProps {
  mode: "sheet" | "inline";
  open?: boolean;
  initialTab?: "changes" | "files";
  initialFilePath?: string | null;
  mentionMode?: boolean;
  workspace: string | null;
  roots: string[];
  fileChanges: LinkFileChange[];
  busy: boolean;
  reviewPending: boolean;
  strings: Strings;
  onClose?: () => void;
  onKeep: (files: LinkFileChange[]) => Promise<void>;
  onUndo: (files: LinkFileChange[]) => Promise<void>;
  onOpenInIde: (workspace: string, path?: string) => Promise<void>;
  onPickMention?: (workspace: string, path: string) => void;
  onError: (msg: string) => void;
}

function locate(roots: string[], raw: string) {
  const path = raw.replace(/\\/g, "/");
  const absolute = /^(?:\/|[a-z]:\/)/i.test(path);
  const root = roots
    .filter((r) => path.startsWith(r.replace(/\\/g, "/").replace(/\/+$/, "") + "/"))
    .sort((a, b) => b.length - a.length)[0];
  return { root, absolute };
}

export function InChatFilesSheet(props: InChatFilesSheetProps) {
  if (props.open === false) return null;
  return (
    <RootPicker key={JSON.stringify([props.roots, props.initialFilePath, props.workspace])} {...props} />
  );
}

function RootPicker(props: InChatFilesSheetProps) {
  const { roots, strings: t, initialFilePath: raw } = props;
  const { root } = locate(roots, raw ?? "");
  const [choice, setChoice] = useState<string | null>(
    root ?? (raw && roots.length > 1 ? null : props.workspace),
  );
  const [target, setTarget] = useState(raw);
  const [fullFile, setFullFile] = useState(false);
  const match = locate(roots, target ?? "");
  const invalid = match.absolute && !match.root;
  const selected = invalid ? null : choice;
  const select = (workspace: string) => {
    if (choice || invalid) setTarget(null);
    setChoice(workspace);
  };
  const picker =
    roots.length > 1 || invalid ? (
      <div className="root-picker">
        <label>
          {t.chooseRoot}
          <select
            aria-label={t.chooseRoot}
            value={selected ?? ""}
            onChange={(e) => select(e.target.value)}
          >
            <option value="" disabled>
              {t.chooseRoot}
            </option>
            {roots.map((r) => (
              <option value={r} key={r}>
                {r}
              </option>
            ))}
          </select>
        </label>
        {selected ? (
          <span>{selected}</span>
        ) : (
          <span>
            {invalid ? t.wrongRoot : t.reviewRoot} · {target}
          </span>
        )}
      </div>
    ) : null;
  return (
    <FilesPane
      {...props}
      key={JSON.stringify([choice, target, fullFile])}
      initialTab={fullFile ? "files" : props.initialTab}
      workspace={selected}
      initialFilePath={target}
      picker={picker}
      onChangeFile={(path) => {
        setFullFile(true);
        const match = locate(roots, path);
        if (!match.root && !match.absolute) {
          setTarget(path);
          setChoice(null);
          return;
        }
        if (!match.root) {
          props.onError(t.wrongRoot);
          return;
        }
        setTarget(path);
        setChoice(match.root);
      }}
    />
  );
}

function FilesPane({
  picker,
  onChangeFile,
  roots,
  mode,
  open = true,
  initialTab = "changes",
  initialFilePath = null,
  mentionMode = false,
  workspace,
  fileChanges,
  busy,
  reviewPending,
  strings,
  onClose,
  onKeep,
  onUndo,
  onOpenInIde,
  onPickMention,
  onError,
}: InChatFilesSheetProps & { picker: React.ReactNode; onChangeFile: (path: string) => void }) {
  const [tab, setTab] = useState<"changes" | "files">(mentionMode ? "files" : initialTab);
  const [subPath, setSubPath] = useState("");
  const [entries, setEntries] = useState<LinkFileEntry[]>([]);
  const [preview, setPreview] = useState<{
    path: string;
    content: string;
    truncated: boolean;
  } | null>(null);
  const [imagePreview, setImagePreview] = useState<WorkspaceImageFile | null>(null);
  const [htmlPreviewOpen, setHtmlPreviewOpen] = useState(false);
  const [searchQuery, setSearchQuery] = useState("");
  const [searchResults, setSearchResults] = useState<LinkFileEntry[] | null>(null);
  const [gitDiff, setGitDiff] = useState<LinkGitDiff | null>(null);
  const [expandedDiff, setExpandedDiff] = useState<Record<string, boolean>>({});
  const [pendingUndo, setPendingUndo] = useState<{
    files: LinkFileChange[];
    label: string;
  } | null>(null);
  const [loading, setLoading] = useState(false);
  const [copied, setCopied] = useState(false);

  const request = useRef(0);
  useEffect(
    () => () => {
      request.current++;
    },
    [],
  );
  const loadDir = useCallback(
    async (ws: string, dirPath: string) => {
      const current = ++request.current;
      setLoading(true);
      try {
        const list = await mobileBridge.listFiles(ws, dirPath);
        if (current !== request.current) return;
        setEntries(list);
        setSubPath(dirPath);
        setPreview(null);
        setImagePreview(null);
      } catch (e) {
        if (current === request.current) onError(String(e));
      } finally {
        if (current === request.current) setLoading(false);
      }
    },
    [onError],
  );

  const openFilePreview = useCallback(
    async (ws: string, filePath: string) => {
      const current = ++request.current;
      setLoading(true);
      try {
        if (IMAGE_EXT_RE.test(filePath)) {
          const img = await mobileBridge.readImage(ws, filePath);
          if (current !== request.current) return;
          setPreview(null);
          setImagePreview(img);
        } else {
          const file = await mobileBridge.readFile(ws, filePath);
          if (current !== request.current) return;
          setImagePreview(null);
          setPreview(file);
        }
        setTab("files");
      } catch (e) {
        if (current === request.current) onError(String(e));
      } finally {
        if (current === request.current) setLoading(false);
      }
    },
    [onError],
  );

  useEffect(() => {
    if (!workspace || !searchQuery.trim()) {
      setSearchResults(null);
      return;
    }
    let cancelled = false;
    const timer = window.setTimeout(() => {
      void mobileBridge
        .searchFiles(workspace, searchQuery.trim())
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
  }, [workspace, searchQuery]);

  const loadGitFallback = useCallback(async (ws: string) => {
    try {
      const d = await mobileBridge.gitDiff(ws);
      setGitDiff(d);
    } catch {
      // Non-git workspace is fine.
    }
  }, []);

  useEffect(() => {
    if (!open || !workspace) return;
    if (mentionMode) {
      setTab("files");
      setPreview(null);
      void loadDir(workspace, "");
      return;
    }
    if (initialFilePath) {
      const normalized = normalizeRelative(workspace, initialFilePath);
      const matchingChange = fileChanges.find(
        (c) => c.path === initialFilePath || c.path === normalized,
      );
      if (matchingChange && initialTab === "changes") {
        setTab("changes");
        setExpandedDiff((prev) => ({ ...prev, [matchingChange.path]: true }));
      } else {
        void openFilePreview(workspace, normalized);
      }
      return;
    }
    const targetTab =
      initialTab === "changes" && fileChanges.length === 0 && mode === "inline" ? "files" : initialTab;
    setTab(targetTab);
    setPreview(null);
    void loadDir(workspace, "");
    if (fileChanges.length === 0) {
      void loadGitFallback(workspace);
    }
  }, [
    open,
    workspace,
    mentionMode,
    initialTab,
    initialFilePath,
    loadDir,
    openFilePreview,
    loadGitFallback,
    fileChanges.length,
    mode,
  ]);

  if (mode === "sheet" && !open) return null;

  const parentPath = subPath.includes("/") ? subPath.split("/").slice(0, -1).join("/") : "";

  const handleConfirmUndo = async () => {
    if (!pendingUndo) return;
    const target = pendingUndo;
    setPendingUndo(null);
    await onUndo(target.files);
  };

  const renderDiffLines = (diffText: string) => <DiffLinesView diff={diffText} />;

  const body = (
    <div className={`inchat-workbench ${mode === "inline" ? "is-inline" : "is-sheet"}`}>
      {mode === "sheet" && <div className="sheet-handle" />}

      <div className="inchat-head">
        <div className="inchat-head-left">
          {preview || imagePreview ? (
            <button
              type="button"
              className="icon-text-btn"
              onClick={() => {
                setPreview(null);
                setImagePreview(null);
                if (workspace && entries.length === 0) void loadDir(workspace, subPath);
              }}
            >
              ‹ {strings.inChatFiles}
            </button>
          ) : (
            <strong className="inchat-title">
              {mentionMode
                ? strings.attachFile
                : workspace
                  ? workspaceDisplayName(workspace)
                  : strings.inChatFiles}
            </strong>
          )}
        </div>
        <div className="inchat-head-right">
          {workspace && (
            <button
              type="button"
              className="pill-btn ide-open-btn"
              disabled={busy}
              onClick={() => void onOpenInIde(workspace, preview?.path ?? imagePreview?.path)}
              title={strings.openInCursorIde}
            >
              Cursor IDE ↗
            </button>
          )}
          {mode === "sheet" && onClose && (
            <button type="button" className="icon-text-btn" onClick={onClose}>
              {strings.done}
            </button>
          )}
        </div>
      </div>

      {picker}
      {!mentionMode && !preview && !imagePreview && (
        <div className="inchat-seg-wrap">
          <div className="segmented">
            <button
              type="button"
              className={tab === "changes" ? "is-active" : ""}
              onClick={() => {
                setTab("changes");
                if (workspace && fileChanges.length === 0 && !gitDiff) {
                  void loadGitFallback(workspace);
                }
              }}
            >
              {strings.inChatChanges}
              {fileChanges.length > 0 ? ` (${fileChanges.length})` : ""}
            </button>
            <button
              type="button"
              className={tab === "files" ? "is-active" : ""}
              onClick={() => {
                setTab("files");
                if (workspace && entries.length === 0) {
                  void loadDir(workspace, subPath);
                }
              }}
            >
              {strings.inChatFiles}
            </button>
          </div>
        </div>
      )}

      {pendingUndo && (
        <div className="undo-confirm-bar">
          <div className="undo-confirm-copy">
            <strong>{strings.confirmUndoTitle}</strong>
            <span>{pendingUndo.label}</span>
          </div>
          <div className="undo-confirm-actions">
            <button type="button" className="pill-btn" onClick={() => setPendingUndo(null)}>
              {strings.cancel}
            </button>
            <button
              type="button"
              className="pill-btn pill-btn-danger-solid"
              disabled={busy}
              onClick={() => void handleConfirmUndo()}
            >
              {strings.confirmUndoBtn}
            </button>
          </div>
        </div>
      )}

      {!workspace ? (
        <div className="empty-inline">{picker ? null : strings.noWorkspaces}</div>
      ) : imagePreview ? (
        <div className="inchat-scroll image-preview-scroll">
          <div className="preview-toolbar">
            <span className="preview-path">{imagePreview.path}</span>
            <span className="muted-sm">{formatFileSize(imagePreview.size_bytes)}</span>
          </div>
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
      ) : preview ? (
        <div className="inchat-scroll">
          <div className="preview-toolbar">
            <span className="preview-path">{preview.path}</span>
            <div className="inline-actions">
              {HTML_EXT_RE.test(preview.path) && (
                <button
                  type="button"
                  className="pill-btn pill-btn-accent"
                  onClick={() => setHtmlPreviewOpen(true)}
                >
                  {strings.previewHtml}
                </button>
              )}
              {onPickMention && (
                <button
                  type="button"
                  className="pill-btn pill-btn-accent"
                  onClick={() => {
                    onPickMention(workspace, preview.path);
                    onClose?.();
                  }}
                >
                  @{strings.insertMention}
                </button>
              )}
              <button
                type="button"
                className="pill-btn"
                onClick={() => {
                  void navigator.clipboard.writeText(preview.content).then(() => {
                    setCopied(true);
                    window.setTimeout(() => setCopied(false), 1400);
                  });
                }}
              >
                {copied ? strings.copied : strings.copy}
              </button>
            </div>
          </div>
          {preview.truncated && <div className="muted-banner">{strings.truncatedHint}</div>}
          <CodeViewer content={preview.content} strings={strings} />
          <HtmlPreviewModal
            open={htmlPreviewOpen}
            path={preview.path}
            html={preview.content}
            strings={strings}
            onClose={() => setHtmlPreviewOpen(false)}
            onOpenInIde={busy ? undefined : () => void onOpenInIde(workspace, preview.path)}
          />
        </div>
      ) : tab === "changes" ? (
        <div className="inchat-scroll">
          {fileChanges.length > 0 ? (
            <div className="changes-list">
              <div className="changes-bulk-bar">
                <span className="muted-sm">
                  {fileChanges.length} {strings.pendingChangesLabel}
                </span>
                <div className="inline-actions">
                  <button
                    type="button"
                    className="pill-btn pill-btn-danger"
                    disabled={busy || !canUndo(fileChanges)}
                    onClick={() =>
                      setPendingUndo({ files: fileChanges, label: describeUndo(fileChanges, strings) })
                    }
                  >
                    {strings.undoAll}
                  </button>
                  <button
                    type="button"
                    className="pill-btn pill-btn-accent"
                    disabled={busy || !canKeep(fileChanges)}
                    onClick={() => void onKeep(fileChanges)}
                  >
                    {strings.keepAll}
                  </button>
                </div>
              </div>

              {fileChanges.map((fc) => {
                const expanded = expandedDiff[fc.path] ?? fileChanges.length <= 3;
                return (
                  <div key={fc.path} className="change-card">
                    <div
                      className="change-card-head"
                      onClick={() => setExpandedDiff((prev) => ({ ...prev, [fc.path]: !expanded }))}
                    >
                      <div className="change-card-meta">
                        <span className={`change-kind-badge is-${fc.kind}`}>
                          {fc.kind === "unknown"
                            ? "?"
                            : fc.kind === "deleted"
                              ? strings.fileDeleted
                              : fc.kind === "added"
                                ? strings.fileAdded
                                : strings.fileModified}
                        </span>
                        <span className="change-path">{fc.path}</span>
                      </div>
                      <div className="change-stats">
                        {fc.added_lines > 0 && <span className="stat-add">+{fc.added_lines}</span>}
                        {fc.removed_lines > 0 && <span className="stat-del">-{fc.removed_lines}</span>}
                      </div>
                    </div>

                    <div className="change-card-actions">
                      <button
                        type="button"
                        className="mini-btn"
                        disabled={fc.kind === "deleted"}
                        onClick={() =>
                          roots.length > 1
                            ? onChangeFile(fc.path)
                            : void openFilePreview(workspace, fc.path)
                        }
                      >
                        {strings.viewFullFile}
                      </button>
                      <button
                        type="button"
                        className="mini-btn is-danger"
                        disabled={busy || !canUndo([fc])}
                        onClick={() =>
                          setPendingUndo({
                            files: [fc],
                            label: describeUndo([fc], strings),
                          })
                        }
                      >
                        {strings.undo}
                      </button>
                      <button
                        type="button"
                        className="mini-btn is-accent"
                        disabled={busy || !canKeep([fc])}
                        onClick={() => void onKeep([fc])}
                      >
                        {strings.keep}
                      </button>
                    </div>

                    {reviewNote(fc, strings, reviewPending) && <p className="review-note">{reviewNote(fc, strings, reviewPending)}</p>}
                    {expanded && fc.diff && renderDiffLines(fc.diff)}
                  </div>
                );
              })}
            </div>
          ) : (
            <div className="diff-shell">
              <div className="empty-inline">{strings.noSessionChanges}</div>
              {gitDiff && (gitDiff.diff.trim() || gitDiff.status_lines.length > 0) && (
                <>
                  <div className="diff-branch">
                    {strings.gitDiffFallback} · <strong>{gitDiff.branch || "HEAD"}</strong>
                  </div>
                  {gitDiff.status_lines.length > 0 && (
                    <div className="diff-status-list">
                      {gitDiff.status_lines.map((line, idx) => (
                        <div key={idx}>{line}</div>
                      ))}
                    </div>
                  )}
                  {gitDiff.diff && renderDiffLines(gitDiff.diff)}
                </>
              )}
            </div>
          )}
        </div>
      ) : (
        <div className="inchat-scroll">
          <div className="file-search-bar">
            <input
              type="search"
              className="file-search-input"
              value={searchQuery}
              onChange={(e) => setSearchQuery(e.target.value)}
              placeholder={strings.searchFilesPlaceholder}
            />
            {searchQuery && (
              <button type="button" className="search-clear" onClick={() => setSearchQuery("")}>
                ×
              </button>
            )}
          </div>
          {!searchResults && subPath && (
            <button
              type="button"
              className="file-row file-row-up"
              onClick={() => void loadDir(workspace, parentPath)}
            >
              <span className="file-glyph">↩</span>
              <span className="file-name">.. ({subPath})</span>
            </button>
          )}
          {loading && <div className="empty-inline">…</div>}
          {!loading && (searchResults ?? entries).length === 0 ? (
            <div className="empty-inline">{strings.emptyDir}</div>
          ) : (
            <div className="file-list">
              {(searchResults ?? entries).map((entry) => (
                <div key={entry.path} className="file-row-wrap">
                  <button
                    type="button"
                    className="file-row"
                    onClick={() => {
                      if (entry.is_dir) {
                        void loadDir(workspace, entry.path);
                      } else if (mentionMode && onPickMention) {
                        onPickMention(workspace, entry.path);
                        onClose?.();
                      } else {
                        void openFilePreview(workspace, entry.path);
                      }
                    }}
                  >
                    <span className="file-glyph">
                      {entry.is_dir ? "📁" : IMAGE_EXT_RE.test(entry.name) ? "🖼" : "📄"}
                    </span>
                    <span className="file-name">{searchResults ? entry.path : entry.name}</span>
                    <span className="file-meta">
                      {entry.is_dir
                        ? "›"
                        : mentionMode
                          ? `@${strings.insertMention}`
                          : formatFileSize(entry.size_bytes)}
                    </span>
                  </button>
                </div>
              ))}
            </div>
          )}
        </div>
      )}
    </div>
  );

  if (mode === "inline") {
    return body;
  }

  return (
    <div className="sheet-backdrop" onClick={onClose}>
      <div className="sheet sheet-files" onClick={(e) => e.stopPropagation()}>
        {body}
      </div>
    </div>
  );
}

function normalizeRelative(workspace: string, rawPath: string): string {
  const cleanWs = workspace.replace(/\\/g, "/").replace(/\/+$/, "");
  const cleanRaw = rawPath.replace(/\\/g, "/");
  if (cleanRaw.startsWith(cleanWs + "/")) {
    return cleanRaw.slice(cleanWs.length + 1);
  }
  return cleanRaw.replace(/^\.?\//, "");
}
