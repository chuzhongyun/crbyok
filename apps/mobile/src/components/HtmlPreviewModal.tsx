import { useState } from "react";
import type { Strings } from "../i18n/strings";

interface HtmlPreviewModalProps {
  open: boolean;
  path: string;
  html: string;
  strings: Strings;
  onClose: () => void;
  onOpenInIde?: () => void;
}

export function HtmlPreviewModal({
  open,
  path,
  html,
  strings,
  onClose,
  onOpenInIde,
}: HtmlPreviewModalProps) {
  const [viewport, setViewport] = useState<"mobile" | "desktop">("mobile");
  const [reloadKey, setReloadKey] = useState(0);

  if (!open) return null;

  const fileName = path.split("/").pop() || path;

  return (
    <div className="html-preview-overlay">
      <header className="nav-bar">
        <button type="button" className="icon-text-btn" onClick={onClose}>
          {strings.done}
        </button>
        <div className="nav-title-stack">
          <div className="nav-title">{fileName}</div>
          <div className="nav-subtitle">{strings.htmlLivePreview}</div>
        </div>
        <div className="nav-right-group">
          <button
            type="button"
            className="mini-btn"
            onClick={() => setViewport((v) => (v === "mobile" ? "desktop" : "mobile"))}
          >
            {viewport === "mobile" ? strings.viewportMobile : strings.viewportDesktop}
          </button>
          <button
            type="button"
            className="nav-icon-btn"
            aria-label="Reload"
            onClick={() => setReloadKey((k) => k + 1)}
          >
            ↻
          </button>
        </div>
      </header>

      <div className={`html-preview-stage ${viewport === "desktop" ? "is-desktop" : ""}`}>
        <iframe
          key={reloadKey}
          title={fileName}
          className="html-preview-frame"
          sandbox="allow-scripts"
          srcDoc={html}
        />
      </div>

      {onOpenInIde && (
        <div className="html-preview-foot">
          <button type="button" className="pill-btn" onClick={onOpenInIde}>
            {strings.openInCursorIde} ↗
          </button>
        </div>
      )}
    </div>
  );
}
