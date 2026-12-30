export const LINK_PROTOCOL_VERSION = 2;
import type { LinkFileEntry, LinkGitDiff, LinkSkill, SessionView, TaskOutput, WorkspaceImageFile } from "./types";

export interface RemoteClient {
  sessionAction<T = unknown>(connectionId: number, method: string, params: Record<string, unknown>): Promise<T>;
  listFiles(workspace: string, path: string): Promise<LinkFileEntry[]>;
  readFile(workspace: string, path: string): Promise<{ path: string; content: string; truncated: boolean }>;
  readImage(workspace: string, path: string): Promise<WorkspaceImageFile>;
  searchFiles(workspace: string, query: string): Promise<LinkFileEntry[]>;
  gitDiff(workspace: string, path?: string): Promise<LinkGitDiff>;
  listSkills(client?: string): Promise<LinkSkill[]>;
  listenSession(listener: (view: SessionView) => void): Promise<() => void>;
  listenOutput(listener: (output: TaskOutput) => void): Promise<() => void>;
  setAway(away: boolean): Promise<void>;
  disconnect(): Promise<void>;
}

// seq orders one client's materialized snapshots, never Cursor events.
export function acceptView(previous: SessionView | null, next: SessionView, connection: number, session: string, serial: number) {
  if (next.session_id !== session || next.serial !== serial ||
      (next.connection_id != null && next.connection_id !== connection) ||
      (previous?.serial === serial && previous.seq > next.seq)) return previous;
  return next;
}
