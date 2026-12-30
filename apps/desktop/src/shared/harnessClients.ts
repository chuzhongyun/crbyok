import type { IconifyIcon } from "@iconify/react/offline";
import cursorIconUrl from "../design/assets/icons/cursor.svg";
import type { HarnessClient, SidebarClientItem } from "../api/generated";
import {
  formatCursorDisplayName,
  useCursorDisplayNameMode,
  type CursorDisplayNameMode,
} from "../app/preferences";
import { claudeIcon, openAiIcon } from "../ui/icons";

export const ALL_HARNESS_CLIENTS: readonly HarnessClient[] = ["cursor", "codex", "claude_code", "claude_desktop"];
export const SIDEBAR_HARNESS_CLIENTS = ALL_HARNESS_CLIENTS;

export function canAddSidebarClient(items: readonly SidebarClientItem[]) {
  return SIDEBAR_HARNESS_CLIENTS.some((id) => !items.some((item) => item.client === id && item.visible));
}

export type ClientMeta = {
  id: HarnessClient;
  label: string;
  sidebarLabel: string;
  shortLabel: string;
  icon: IconifyIcon | string;
};

export function getHarnessClientList(mode: CursorDisplayNameMode): readonly ClientMeta[] {
  const cursorLabel = formatCursorDisplayName(mode);
  return [
    {
      id: "cursor",
      label: cursorLabel,
      sidebarLabel: cursorLabel,
      shortLabel: cursorLabel,
      icon: cursorIconUrl,
    },
    { id: "codex", label: "Codex", sidebarLabel: "Codex", shortLabel: "Codex", icon: openAiIcon },
    { id: "claude_code", label: "Claude Code", sidebarLabel: "Claude Code", shortLabel: "Claude", icon: claudeIcon },
    { id: "claude_desktop", label: "Claude Desktop", sidebarLabel: "Claude Desktop", shortLabel: "Claude Desktop", icon: claudeIcon },
  ];
}

export function useHarnessClientList(): readonly ClientMeta[] {
  return getHarnessClientList(useCursorDisplayNameMode());
}

export const harnessRoutes: Record<HarnessClient, string> = {
  cursor: "/harness/cursor",
  codex: "/harness/codex",
  claude_code: "/harness/claude-code",
  claude_desktop: "/harness/claude-desktop",
};
