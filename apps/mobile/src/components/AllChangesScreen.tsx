import { canKeep, canUndo, describeUndo, reviewNote } from "@crbyok/remote-ui";
import { useState } from "react";
import type { LinkFileChange } from "../bridge";
import type { Strings } from "../i18n/strings";
import { DiffLinesView } from "@crbyok/remote-ui";

interface AllChangesScreenProps {
  fileChanges: LinkFileChange[];
  autoKeep: boolean;
  busy: boolean;
  reviewPending: boolean;
  strings: Strings;
  onBack: () => void;
  onToggleAutoKeep: (next: boolean) => void;
  onKeep: (files: LinkFileChange[]) => Promise<void>;
  onUndo: (files: LinkFileChange[]) => Promise<void>;
  onOpenFile: (path: string) => void;
}

export function AllChangesScreen({
  fileChanges,
  autoKeep,
  busy,
  reviewPending,
  strings,
  onBack,
  onToggleAutoKeep,
  onKeep,
  onUndo,
  onOpenFile,
}: AllChangesScreenProps) {
  const [expanded, setExpanded] = useState<Record<string, boolean>>({});
  const [confirmUndo, setConfirmUndo] = useState<{
    files: LinkFileChange[];
    message: string;
  } | null>(null);

  const runUndo = async () => {
    if (!confirmUndo) return;
    const target = confirmUndo;
    setConfirmUndo(null);
    await onUndo(target.files);
  };

  return (
    <div className="screen all-changes-screen">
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
          <div className="nav-title">{strings.allChangesTitle}</div>
        </div>

        <span className="nav-spacer" />
      </header>

      <div className="screen-scroll all-changes-body">
        <div className="all-changes-section-label">
          {strings.changesSectionPrefix} · {fileChanges.length} {strings.fileCountUnit}
        </div>

        {confirmUndo && (
          <div className="undo-confirm-bar">
            <div className="undo-confirm-copy">
              <strong>{strings.confirmUndoTitle}</strong>
              <span>{confirmUndo.message}</span>
            </div>
            <div className="undo-confirm-actions">
              <button type="button" className="pill-btn" onClick={() => setConfirmUndo(null)}>
                {strings.cancel}
              </button>
              <button
                type="button"
                className="pill-btn pill-btn-danger-solid"
                disabled={busy}
                onClick={() => void runUndo()}
              >
                {strings.confirmUndoBtn}
              </button>
            </div>
          </div>
        )}

        {fileChanges.length === 0 ? (
          <div className="inset-card padded-card">
            <div className="empty-inline">{strings.noSessionChanges}</div>
          </div>
        ) : (
          <>
            <div className="inset-card">
              {fileChanges.map((fc) => {
                const isOpen = Boolean(expanded[fc.path]);
                return (
                  <div key={fc.path} className="ac-file-block">
                    <button
                      type="button"
                      className="ac-file-row"
                      onClick={() => setExpanded((prev) => ({ ...prev, [fc.path]: !isOpen }))}
                    >
                      <span className="ac-file-icon">📄</span>
                      <span className="ac-file-name">{fc.path}</span>
                      <span className="change-stats">
                        {fc.added_lines > 0 && <span className="stat-add">+{fc.added_lines}</span>}
                        {fc.removed_lines > 0 && <span className="stat-del">-{fc.removed_lines}</span>}
                      </span>
                    </button>

                    {isOpen && (
                      <div className="ac-file-detail">
                        <div className="ac-file-actions">
                          <button
                            type="button"
                            className="mini-btn"
                            disabled={fc.kind === "deleted"}
                            onClick={() => onOpenFile(fc.path)}
                          >
                            {strings.viewFullFile}
                          </button>
                          <button
                            type="button"
                            className="mini-btn is-danger"
                            disabled={busy || !canUndo([fc])}
                            onClick={() =>
                              setConfirmUndo({
                                files: [fc],
                                message: describeUndo([fc], strings),
                              })
                            }
                          >
                            {strings.undoActionShort}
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
                        {reviewNote(fc, strings, reviewPending) && (
                          <p className="review-note">{reviewNote(fc, strings, reviewPending)}</p>
                        )}
                        {fc.diff && <DiffLinesView diff={fc.diff} maxHeight={280} />}
                      </div>
                    )}
                  </div>
                );
              })}
            </div>

            <div className="ac-bulk-grid">
              <button
                type="button"
                className="ac-btn ac-btn-secondary"
                disabled={busy || !canUndo(fileChanges)}
                onClick={() =>
                  setConfirmUndo({
                    files: fileChanges,
                    message: describeUndo(fileChanges, strings),
                  })
                }
              >
                {strings.undoAll}
              </button>
              <button
                type="button"
                className="ac-btn ac-btn-primary"
                disabled={busy || !canKeep(fileChanges)}
                onClick={() => void onKeep(fileChanges)}
              >
                {strings.keepAll}
              </button>
            </div>
          </>
        )}

        <div className="inset-card">
          <div className="ac-toggle-row">
            <span>{strings.autoKeepTitle}</span>
            <button
              type="button"
              role="switch"
              aria-checked={autoKeep}
              className={`ios-toggle ${autoKeep ? "is-on" : ""}`}
              onClick={() => onToggleAutoKeep(!autoKeep)}
            >
              <span className="ios-toggle-thumb" />
            </button>
          </div>
        </div>
        <div className="ac-toggle-hint">{strings.autoKeepDesc}</div>
      </div>
    </div>
  );
}
