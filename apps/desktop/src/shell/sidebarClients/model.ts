import type {
  ClientRuntimePresence,
  CodexHarnessStatus,
  ClaudeDesktopHarnessStatus,
  CursorHarnessStatus,
  HarnessClient,
  SidebarClientItem,
} from "../../api/generated";
import { SIDEBAR_HARNESS_CLIENTS } from "../../shared/harnessClients";

export type ClientStatus = {
  detection: "checking" | "failed" | "detected" | "missing" | "config";
  taken: boolean;
  attention: boolean;
};
export type ClientStatuses = Record<HarnessClient, ClientStatus>;

function runtimeDetection(runtimes: ClientRuntimePresence[]): ClientStatus["detection"] {
  if (runtimes.some((r) => r.installed && r.note !== "config_only" && r.note !== "claude_desktop_isolation_hint"))
    return "detected";
  return runtimes.some((r) => r.note === "config_only") ? "config" : "missing";
}

type StatusData =
  | Pick<
      CursorHarnessStatus,
      | "cursor_version"
      | "cursor_running"
      | "settings_applied"
      | "integration"
      | "molten_relay_enabled"
      | "molten_relay_state"
    >
  | Pick<CodexHarnessStatus, "config_state" | "enabled" | "runtimes">
  | Pick<ClaudeDesktopHarnessStatus, "installed" | "config_state" | "enabled">;

export function clientStatus({ data, isError }: { data?: StatusData; isError?: boolean }): ClientStatus {
  if (!data) return { detection: isError ? "failed" : "checking", taken: false, attention: false };
  if ("integration" in data) {
    return {
      detection: isError ? "failed" : data.cursor_running || data.cursor_version?.trim() ? "detected" : "missing",
      taken: data.settings_applied,
      attention:
        (data.integration !== "disabled" && data.integration !== "enabled") ||
        (data.integration === "enabled" && !data.settings_applied) ||
        Boolean(data.molten_relay_enabled && data.molten_relay_state === "outdated"),
    };
  }
  if ("installed" in data) {
    return {
      detection: isError ? "failed" : data.installed ? "detected" : "missing",
      taken: data.enabled && data.config_state === "applied",
      attention: data.config_state === "conflict" || data.config_state === "port_mismatch" || (data.enabled && data.config_state !== "applied"),
    };
  }
  return {
    detection: isError ? "failed" : runtimeDetection(data.runtimes),
    taken: data.enabled && data.config_state === "applied",
    attention:
      data.config_state === "conflict" ||
      data.config_state === "port_mismatch" ||
      (data.enabled && data.config_state !== "applied"),
  };
}

export function allVisible(): SidebarClientItem[] {
  return SIDEBAR_HARNESS_CLIENTS.map((client) => ({ client, visible: true }));
}

export function suggestedLayout(statuses: Partial<ClientStatuses>) {
  const items = SIDEBAR_HARNESS_CLIENTS.map((client) => {
    const status = statuses[client];
    if (!status) return {client,visible:false};
    return { client, visible: status.taken || status.attention || status.detection === "detected" };
  });
  return items.some((item) => item.visible) ? items : allVisible();
}

export function moveClient(items: SidebarClientItem[], from: number, to: number) {
  const next = items.slice();
  next.splice(to, 0, ...next.splice(from, 1));
  return next;
}
