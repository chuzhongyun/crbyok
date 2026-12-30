import type { AgentMode } from "../bridge";
import type { Strings } from "../i18n/strings";

interface ModePickerSheetProps {
  open: boolean;
  activeMode: AgentMode;
  strings: Strings;
  onSelect: (mode: AgentMode) => void;
  onClose: () => void;
}

export function modeBadgeMeta(mode: AgentMode, strings: Strings): {
  icon: string;
  label: string;
  desc: string;
} {
  switch (mode) {
    case "plan":
      return { icon: "▤", label: strings.modePlan, desc: strings.modePlanDesc };
    case "ask":
      return { icon: "?", label: strings.modeAsk, desc: strings.modeAskDesc };
    case "debug":
      return { icon: "⌖", label: strings.modeDebug, desc: strings.modeDebugDesc };
    case "agent":
    default:
      return { icon: "∞", label: strings.modeAgent, desc: strings.modeAgentDesc };
  }
}

export function normalizeAgentMode(raw?: string | null): AgentMode {
  switch (raw?.toLowerCase()) {
    case "plan":
      return "plan";
    case "ask":
      return "ask";
    case "debug":
      return "debug";
    default:
      return "agent";
  }
}

const MODES: AgentMode[] = ["agent", "plan", "ask", "debug"];

export function ModePickerSheet({
  open,
  activeMode,
  strings,
  onSelect,
  onClose,
}: ModePickerSheetProps) {
  if (!open) return null;

  return (
    <div className="sheet-backdrop" onClick={onClose}>
      <div className="sheet" onClick={(e) => e.stopPropagation()}>
        <div className="sheet-handle" />
        <div className="sheet-header">
          <strong>{strings.chooseMode}</strong>
          <button type="button" className="icon-text-btn" onClick={onClose}>
            {strings.done}
          </button>
        </div>

        <div className="sheet-list">
          {MODES.map((m) => {
            const meta = modeBadgeMeta(m, strings);
            const selected = activeMode === m;
            return (
              <button
                key={m}
                type="button"
                className={`sheet-row sheet-row-btn mode-row ${selected ? "is-selected" : ""}`}
                onClick={() => {
                  onSelect(m);
                  onClose();
                }}
              >
                <span className={`mode-icon mode-icon-${m}`}>{meta.icon}</span>
                <div className="sheet-row-main">
                  <div className="sheet-row-title">{meta.label}</div>
                  <div className="muted-sm">{meta.desc}</div>
                </div>
                {selected && <span className="check-mark">✓</span>}
              </button>
            );
          })}
        </div>
      </div>
    </div>
  );
}
