import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

import type { LinkFileEntry, LinkGitDiff, LinkSkill, LinkStateSnapshot, SessionView, TaskOutput, WorkspaceImageFile } from "@crbyok/remote-ui/types";
import type { RemoteClient } from "@crbyok/remote-ui";
export type * from "@crbyok/remote-ui/types";

export interface PairedComputer {
  device_id: string;
  name: string;
  direct_only: boolean;
  relays: string[];
  addrs: string[];
  paired_at_ms: number;
  last_connected_ms: number | null;
}

export interface NearbyComputer {
  fullname: string;
  name: string;
  public_key_b64url: string;
  pairing: boolean;
  addrs: string[];
}

export interface PendingPairingSession {
  desktop_device_id: string;
  desktop_name: string;
  safety_code: string;
  approval_required: boolean;
}

export interface ConnectionMetrics {
  dns_resolved?: boolean | null;
  path_kind: "lan_direct" | "p2p_direct" | "relay" | "unknown";
  rtt_ms: number | null;
  remote_addr: string | null;
}

export interface ActiveConnectionStatus {
  connection_id: number;
  connected: boolean;
  device_id: string | null;
  name: string | null;
  metrics: ConnectionMetrics | null;
  state: LinkStateSnapshot | null;
}

export interface OfflineComputerCache {
  synced_ms: number;
  state: LinkStateSnapshot | null;
  sessions: Record<string, SessionView>;
}

export const mobileBridge = {
  identity: () => invoke<{ device_id: string; fingerprint: string }>("mobile_identity"),
  listComputers: () => invoke<PairedComputer[]>("list_computers"),
  listNearby: () => invoke<NearbyComputer[]>("list_nearby_computers"),
  removeComputer: (deviceId: string, revoke: boolean) =>
    invoke<void>("remove_computer", { deviceId, revoke }),
  cacheEnabled: () => invoke<boolean>("cache_enabled"),
  configureCache: (enabled: boolean) => invoke<void>("configure_cache", { enabled }),
  launchUrls: () => invoke<string[] | null>("plugin:deep-link|get_current"),
  listenUrls: (cb: (urls: string[]) => void) =>
    listen<string[]>("deep-link://new-url", (ev) => cb(ev.payload)),
  listenResync: (cb: (serial: number) => void) =>
    listen<number>("remote://resync", (ev) => cb(ev.payload)),
  beginPairing: (args: {
    uri?: string;
    nearbyPubkeyB64url?: string;
    nearbyAddrs?: string[];
    phoneName: string;
  }) => invoke<PendingPairingSession>("begin_pairing", args),
  finishPairing: (accept: boolean) => invoke<PairedComputer>("finish_pairing", { accept }),
  connectComputer: (deviceId: string, phoneName: string) =>
    invoke<ActiveConnectionStatus>("connect_computer", { deviceId, phoneName }),
  disconnect: () => invoke<void>("disconnect_computer"),
  connectionStatus: () => invoke<ActiveConnectionStatus>("connection_status"),
  loadOfflineCache: (deviceId: string) =>
    invoke<OfflineComputerCache>("load_offline_cache", { deviceId }),
  setAway: (away: boolean) => invoke<void>("set_away", { away }),
  launchCursor: () => invoke<{ ok: boolean }>("launch_cursor"),
  sessionAction: <T = unknown>(connectionId: number, method: string, params: Record<string, unknown>) =>
    invoke<T>("session_action", { connectionId, method, params }),
  listFiles: (workspace: string, path: string) =>
    invoke<LinkFileEntry[]>("list_workspace_files", { workspace, path }),
  readFile: (workspace: string, path: string) =>
    invoke<{ path: string; content: string; truncated: boolean }>("read_workspace_file", {
      workspace,
      path,
    }),
  readImage: (workspace: string, path: string) =>
    invoke<WorkspaceImageFile>("read_workspace_image", { workspace, path }),
  searchFiles: (workspace: string, query: string) =>
    invoke<LinkFileEntry[]>("search_workspace_files", { workspace, query }),
  gitDiff: (workspace: string, path?: string) =>
    invoke<LinkGitDiff>("workspace_git_diff", { workspace, path }),
  listSkills: (client?: string) => invoke<LinkSkill[]>("list_skills", { client }),
  listenStatus: (cb: (status: ActiveConnectionStatus) => void): Promise<UnlistenFn> =>
    listen<ActiveConnectionStatus>("remote://status", (ev) => cb(ev.payload)),
  listenOutput: (cb: (output: TaskOutput) => void) =>
    listen<TaskOutput>("remote://output", (ev) => cb(ev.payload)),
  listenSession: (cb: (view: SessionView) => void): Promise<UnlistenFn> =>
    listen<SessionView>("remote://session", (ev) => cb(ev.payload)),
  listenNearby: (cb: (nearby: NearbyComputer[]) => void): Promise<UnlistenFn> =>
    listen<NearbyComputer[]>("remote://nearby", (ev) => cb(ev.payload)),
  listenDisconnected: (
    cb: (payload: { device_id: string; connection_id: number }) => void,
  ): Promise<UnlistenFn> =>
    listen<{ device_id: string; connection_id: number }>("remote://disconnected", (ev) =>
      cb(ev.payload),
    ),
} satisfies RemoteClient & Record<string, unknown>;
