import type { Strings } from "../i18n/strings";

export type MainTab = "chats" | "files" | "settings";

interface TabBarProps {
  active: MainTab;
  onSelect: (tab: MainTab) => void;
  strings: Strings;
  pendingBadge?: number;
}

export function TabBar({ active, onSelect, strings, pendingBadge = 0 }: TabBarProps) {
  return (
    <nav className="tabbar" aria-label="Primary Navigation">
      <button
        type="button"
        className={`tabbar-item ${active === "chats" ? "is-active" : ""}`}
        onClick={() => onSelect("chats")}
      >
        <span className="tabbar-icon-wrap">
          <svg viewBox="0 0 24 24" width="23" height="23" fill="none" stroke="currentColor" strokeWidth="1.9" strokeLinecap="round" strokeLinejoin="round">
            <path d="M21 11.5a8.38 8.38 0 0 1-.9 3.8 8.5 8.5 0 0 1-7.6 4.7 8.38 8.38 0 0 1-3.8-.9L3 21l1.9-5.7a8.38 8.38 0 0 1-.9-3.8 8.5 8.5 0 0 1 4.7-7.6 8.38 8.38 0 0 1 3.8-.9h.5a8.48 8.48 0 0 1 8 8v.5z" />
          </svg>
          {pendingBadge > 0 && <span className="tabbar-badge">{pendingBadge}</span>}
        </span>
        <span className="tabbar-label">{strings.tabChats}</span>
      </button>

      <button
        type="button"
        className={`tabbar-item ${active === "files" ? "is-active" : ""}`}
        onClick={() => onSelect("files")}
      >
        <span className="tabbar-icon-wrap">
          <svg viewBox="0 0 24 24" width="23" height="23" fill="none" stroke="currentColor" strokeWidth="1.9" strokeLinecap="round" strokeLinejoin="round">
            <path d="M22 19a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5l2 3h9a2 2 0 0 1 2 2z" />
          </svg>
        </span>
        <span className="tabbar-label">{strings.tabFiles}</span>
      </button>

      <button
        type="button"
        className={`tabbar-item ${active === "settings" ? "is-active" : ""}`}
        onClick={() => onSelect("settings")}
      >
        <span className="tabbar-icon-wrap">
          <svg viewBox="0 0 24 24" width="23" height="23" fill="none" stroke="currentColor" strokeWidth="1.9" strokeLinecap="round" strokeLinejoin="round">
            <circle cx="12" cy="12" r="3" />
            <path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 0 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 0 1-4 0v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 0 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 0 1 0-4h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 0 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 0 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 0 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 0 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z" />
          </svg>
        </span>
        <span className="tabbar-label">{strings.tabSettings}</span>
      </button>
    </nav>
  );
}
