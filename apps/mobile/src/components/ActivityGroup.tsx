import { useMemo, useState } from "react";
import type { LinkFileChange, LinkSessionItem } from "../bridge";
import type { EffectiveLang, Strings } from "../i18n/strings";
import { DiffLinesView } from "@crbyok/remote-ui";

export type ActivityItem = Extract<LinkSessionItem, { kind: "thinking" } | { kind: "tool" }>;

interface ActivityGroupProps {
  items: ActivityItem[];
  workspace: string | null;
  fileChanges: LinkFileChange[];
  isLive?: boolean;
  lang: EffectiveLang;
  strings: Strings;
  onOpenFile: (path: string, preferChanges?: boolean) => void;
}

function formatDurationSec(totalMs: number, lang: EffectiveLang, strings: Strings): string | null {
  if (totalMs <= 0) return null;
  const secs = Math.max(1, Math.round(totalMs / 1000));
  return lang === "en" ? `${secs}${strings.secUnit}` : `${secs} ${strings.secUnit}`;
}

function basename(path: string): string {
  const clean = path.trim().replace(/[\\/]+$/, "");
  const parts = clean.split(/[\\/]/);
  return parts[parts.length - 1] || clean;
}

function parentDir(path: string, workspace: string | null): string {
  const clean = path.trim().replace(/\\/g, "/");
  const idx = clean.lastIndexOf("/");
  if (idx > 0) return clean.slice(0, idx);
  return workspace || "";
}

function normalizeRelative(workspace: string | null, raw: string): string {
  const cleanRaw = raw.trim().replace(/\\/g, "/");
  if (!workspace) return cleanRaw.replace(/^\.?\//, "");
  const cleanWs = workspace.replace(/\\/g, "/").replace(/\/+$/, "");
  if (cleanRaw.startsWith(cleanWs + "/")) {
    return cleanRaw.slice(cleanWs.length + 1);
  }
  return cleanRaw.replace(/^\.?\//, "");
}

function pluralLabel(template: string, count: number): string {
  return template.replace("{n}", String(count));
}

export function ActivityGroup({
  items,
  workspace,
  fileChanges,
  isLive = false,
  lang,
  strings,
  onOpenFile,
}: ActivityGroupProps) {
  const lastItem = items[items.length - 1];
  const hasRunningTool = items.some((it) => it.kind === "tool" && it.status === "running");
  const liveThinkingId =
    isLive && lastItem?.kind === "thinking" && !lastItem.duration_ms ? lastItem.id : null;
  const hasRunning = hasRunningTool || liveThinkingId !== null;
  const [groupOpen, setGroupOpen] = useState(false);
  const [expandedSteps, setExpandedSteps] = useState<Record<string, boolean>>({});

  const isExpanded = groupOpen || hasRunning;

  const summary = useMemo(() => {
    let totalMs = 0;
    const editedFiles = new Set<string>();
    let totalAdded = 0;
    let totalRemoved = 0;
    let listDirs = 0;
    let readFiles = 0;
    let shellCmds = 0;
    let searches = 0;
    let otherTools = 0;

    for (const item of items) {
      if (item.kind === "thinking") {
        totalMs += item.duration_ms ?? 0;
        continue;
      }
      totalMs += item.duration_ms ?? 0;
      if (item.name === "edit_file") {
        const key = item.file_path || item.output || item.id;
        editedFiles.add(key);
        totalAdded += item.added_lines ?? 0;
        totalRemoved += item.removed_lines ?? 0;
      } else if (item.name === "list_dir") {
        listDirs += 1;
      } else if (item.name === "read_file") {
        readFiles += 1;
      } else if (item.name === "shell") {
        shellCmds += 1;
      } else if (item.name === "grep" || item.name === "glob" || item.name === "web_search") {
        searches += 1;
      } else {
        otherTools += 1;
      }
    }

    const clauses: string[] = [];
    if (listDirs > 0) clauses.push(pluralLabel(strings.summaryListDirs, listDirs));
    if (readFiles > 0) clauses.push(pluralLabel(strings.summaryReadFiles, readFiles));
    if (shellCmds > 0) clauses.push(pluralLabel(strings.summaryRunCmds, shellCmds));
    if (searches > 0) clauses.push(pluralLabel(strings.summarySearches, searches));
    if (otherTools > 0) clauses.push(pluralLabel(strings.summaryTools, otherTools));

    return {
      durLabel: formatDurationSec(totalMs, lang, strings),
      editedCount: editedFiles.size,
      totalAdded,
      totalRemoved,
      clauses,
    };
  }, [items, lang, strings]);

  // Special case: a single standalone Thinking item (no tools) renders as a clean 1-line link.
  if (items.length === 1 && items[0].kind === "thinking") {
    const th = items[0];
    const isThinkingLive = liveThinkingId === th.id;
    const dur = th.duration_ms ? formatDurationSec(th.duration_ms, lang, strings) : null;
    const userPref = expandedSteps[th.id];
    const open = userPref !== undefined ? userPref : isThinkingLive;
    return (
      <div className="act-standalone-think">
        <button
          type="button"
          className="act-inline-trigger"
          onClick={() => setExpandedSteps((prev) => ({ ...prev, [th.id]: !open }))}
        >
          <span className={isThinkingLive ? "shimmer-text" : undefined}>
            {isThinkingLive
              ? strings.thinkingLive
              : dur
                ? `${strings.thoughtPrefix} ${dur}`
                : strings.thinking}
          </span>
          <span className="act-chevron">{open ? "⌄" : "›"}</span>
        </button>
        {open && th.text && (
          <div className={`act-think-body ${isThinkingLive ? "is-live" : ""}`}>{th.text}</div>
        )}
      </div>
    );
  }

  const toggleStep = (id: string) => {
    setExpandedSteps((prev) => ({ ...prev, [id]: !prev[id] }));
  };

  return (
    <div className="act-group">
      {/* Level 0: single lightweight text line */}
      <button type="button" className="act-summary-line" onClick={() => setGroupOpen((prev) => !prev)}>
        <span className={`act-summary-text ${hasRunning ? "shimmer-text" : ""}`}>
          {hasRunning
            ? strings.runningPrefix
            : summary.durLabel
              ? `${strings.processedFor} ${summary.durLabel}`
              : strings.processedFor}
          {summary.editedCount > 0 && (
            <>
              <span className="act-dot">·</span>
              <span>
                {summary.editedCount} {strings.summaryFiles}
              </span>
              {summary.totalAdded > 0 && <span className="stat-add"> +{summary.totalAdded}</span>}
              {summary.totalRemoved > 0 && <span className="stat-del"> -{summary.totalRemoved}</span>}
            </>
          )}
          {summary.clauses.length > 0 && (
            <>
              <span className="act-dot">·</span>
              <span className="act-clauses">{summary.clauses.join(", ")}</span>
            </>
          )}
        </span>
        <span className="act-chevron">{isExpanded ? "⌄" : "›"}</span>
      </button>

      {/* Level 1: lightweight step rows */}
      {isExpanded && (
        <div className="act-steps">
          {items.map((item) => {
            if (item.kind === "thinking") {
              const isThinkingLive = liveThinkingId === item.id;
              const userPref = expandedSteps[item.id];
              const open = userPref !== undefined ? userPref : isThinkingLive;
              const dur = item.duration_ms ? formatDurationSec(item.duration_ms, lang, strings) : null;
              return (
                <div key={item.id} className="act-step">
                  <button
                    type="button"
                    className="act-step-row"
                    onClick={() => setExpandedSteps((prev) => ({ ...prev, [item.id]: !open }))}
                  >
                    <span className={`act-step-verb ${isThinkingLive ? "shimmer-text" : ""}`}>
                      {isThinkingLive
                        ? strings.thinkingLive
                        : dur
                          ? `${strings.thoughtPrefix} ${dur}`
                          : strings.thinking}
                    </span>
                    <span className="act-chevron">{open ? "⌄" : "›"}</span>
                  </button>
                  {open && item.text && (
                    <div className={`act-think-body ${isThinkingLive ? "is-live" : ""}`}>
                      {item.text}
                    </div>
                  )}
                </div>
              );
            }

            const open = Boolean(expandedSteps[item.id]);
            const isFailed = item.status === "failed" || item.status === "rejected";
            const isRunning = item.status === "running";
            const rawPath =
              item.file_path ||
              (item.name === "read_file" || item.name === "edit_file" ? item.output.trim() : "");
            const relPath = rawPath ? normalizeRelative(workspace, rawPath) : "";
            const matchingChange = relPath
              ? fileChanges.find((fc) => fc.path === relPath || fc.path === rawPath.replace(/\\/g, "/"))
              : undefined;

            const effectiveDiff = item.diff || matchingChange?.diff || null;
            const added = item.added_lines ?? matchingChange?.added_lines ?? 0;
            const removed = item.removed_lines ?? matchingChange?.removed_lines ?? 0;

            let verb = strings.verbUsed;
            let subject = item.title || item.name;
            if (item.name === "edit_file") {
              verb = strings.verbEdited;
              subject = rawPath ? basename(rawPath) : item.title || "file";
            } else if (item.name === "read_file") {
              verb = strings.verbRead;
              subject = rawPath ? basename(rawPath) : item.title || "file";
            } else if (item.name === "delete_file") {
              verb = strings.verbDeleted;
              subject = rawPath ? basename(rawPath) : item.title || "file";
            } else if (item.name === "shell") {
              verb = strings.verbRan;
              subject = item.title || item.output.split("\n")[0]?.replace(/^\$\s*/, "") || "shell";
            } else if (item.name === "list_dir") {
              verb = strings.verbListed;
              subject = item.title || ".";
            } else if (item.name === "grep" || item.name === "glob" || item.name === "web_search") {
              verb = strings.verbSearched;
              subject = item.title || item.output || item.name;
            } else if (item.name === "web_fetch") {
              verb = strings.verbFetched;
              subject = item.title || item.name;
            }

            const hasDetail = Boolean(effectiveDiff || item.output.trim() || rawPath);

            return (
              <div key={item.id} className="act-step">
                <button
                  type="button"
                  className="act-step-row"
                  onClick={() => {
                    if (hasDetail) {
                      toggleStep(item.id);
                    }
                  }}
                >
                  {isFailed && <span className="act-fail-icon">!</span>}
                  {isRunning && <span className="act-running-dot" />}
                  <span className="act-step-verb">{verb}</span>
                  <span className="act-step-subject">{subject}</span>
                  {item.name === "edit_file" && isRunning && (
                    <span className="act-step-streaming">
                      {strings.streamingEdit}
                      {item.output.length > 0 ? ` (${item.output.split("\n").length})` : ""}
                    </span>
                  )}
                  {item.name === "edit_file" && !isRunning && (added > 0 || removed > 0) && (
                    <span className="act-step-stats">
                      {added > 0 && <span className="stat-add">+{added}</span>}
                      {removed > 0 && <span className="stat-del">-{removed}</span>}
                    </span>
                  )}
                  {hasDetail && <span className="act-chevron">{open ? "⌄" : "›"}</span>}
                </button>

                {/* Level 2: Inline line-numbered diff card (for edit_file) or compact output */}
                {open && item.name === "edit_file" && effectiveDiff && (
                  <div className="inline-diff-card">
                    <div className="inline-diff-head">
                      <span className="inline-diff-icon">📄</span>
                      <span className="inline-diff-file">{rawPath ? basename(rawPath) : subject}</span>
                      <span className="inline-diff-dir">
                        {rawPath ? parentDir(rawPath, workspace) : ""}
                      </span>
                      {rawPath && (
                        <button
                          type="button"
                          className="inline-diff-jump"
                          aria-label={strings.viewFullFile}
                          onClick={(e) => {
                            e.stopPropagation();
                            onOpenFile(rawPath, true);
                          }}
                        >
                          ↗
                        </button>
                      )}
                    </div>
                    <DiffLinesView diff={effectiveDiff} maxHeight={260} />
                  </div>
                )}

                {open && !(item.name === "edit_file" && effectiveDiff) && (
                  <div className="act-step-detail">
                    {rawPath && (item.name === "read_file" || item.name === "edit_file") ? (
                      <button
                        type="button"
                        className="act-file-open-row"
                        onClick={() => onOpenFile(rawPath, item.name === "edit_file")}
                      >
                        <span className="act-file-path">{rawPath}</span>
                        <span>↗</span>
                      </button>
                    ) : (
                      item.output.trim() && <pre className="tool-output">{item.output}</pre>
                    )}
                  </div>
                )}
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}
