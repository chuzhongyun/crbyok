export interface LinkClientStatus {
  process_running: boolean;
  last_disconnect_ms?: number | null;
  ready: boolean;
  epoch: number;
  id: string;
  label: string;
  supported: boolean;
  enabled: boolean;
  connected: boolean;
}

export interface LinkChoiceOption {
  value: string;
  label: string;
}

export interface LinkModelParams {
  context?: string | null;
  effort?: string | null;
  fast?: boolean;
}

export interface LinkFileChange {
  revision: string;
  restorable: boolean;
  kept_base: boolean;
  matches_cursor: boolean;
  path: string;
  kind: "added" | "modified" | string;
  added_lines: number;
  removed_lines: number;
  diff: string;
}

export type AgentMode = "agent" | "plan" | "ask" | "debug";

export interface LinkModelOption {
  id: string;
  label: string;
  group: string;
  reasoning_levels: string[];
  clients: string[];
  context_options?: LinkChoiceOption[];
  effort_options?: LinkChoiceOption[];
  supports_fast?: boolean;
  default_context?: string | null;
  default_effort?: string | null;
}

export interface LinkWorkspace {
  path: string;
  name: string;
  clients: string[];
}

export type LinkSessionState = "idle" | "running" | "awaiting_input";

export interface PathReference {
  workspace: string;
  path: string;
}
export interface LinkTask {
  id: string;
  label: string;
  shell: boolean;
  queued: boolean;
  can_stop: boolean;
  since_ms: number;
}
export interface TaskOutput {
  task: string;
  session: string;
  connection_id: number;
  serial: number;
  subscription: string;
  tail: string;
  command: string;
  updated: number;
  closed: boolean;
  finished: boolean;
  failed?: boolean;
  gap: boolean;
  exit?: number | null;
  reason?: string;
}
export interface LinkSessionSummary {
  workspace_paths?: string[];
  pinned?: boolean;
  archived?: boolean;
  tasks?: LinkTask[];
  hydrated: boolean;
  session_id: string;
  client: string;
  workspace_path: string | null;
  title: string;
  state: LinkSessionState;
  updated_at_ms: number;
  pending_approvals: number;
  model_id?: string | null;
  model_params?: LinkModelParams | null;
  completed_turn_id?: string;
  last_outcome?: "completed" | "interrupted" | "failed" | string | null;
  preview?: string | null;
}

export interface LinkStateSnapshot {
  clients: LinkClientStatus[];
  workspaces: LinkWorkspace[];
  sessions: LinkSessionSummary[];
  models: LinkModelOption[];
}

export interface LinkContextUsage {
  used_tokens: number;
  max_tokens: number;
}

export interface LinkTurnMetrics {
  duration_ms?: number | null;
  output_tokens?: number | null;
  total_tokens?: number | null;
  tok_per_sec_x100?: number | null;
}

export interface LinkSkill {
  name: string;
  description: string;
  source: string;
  enabled: boolean;
  folder_path: string;
}

export interface LinkImageAttachment {
  mime_type: string;
  data_b64: string;
  width?: number;
  height?: number;
}

export interface LinkImagePreview {
  mime_type: string;
  data_b64: string;
}

export interface LinkQueuedTurn {
  turn_id: string;
  text: string;
}

export interface WorkspaceImageFile {
  path: string;
  mime_type: string;
  data_b64: string | null;
  too_large: boolean;
  size_bytes: number;
}

export type LinkSessionItem =
  | { kind: "user"; id: string; text: string; images?: LinkImagePreview[] }
  | { kind: "thinking"; id: string; text: string; duration_ms?: number | null }
  | { kind: "assistant"; id: string; text: string; metrics?: LinkTurnMetrics | null }
  | {
      kind: "tool";
      id: string;
      call_id: string;
      name: string;
      status: string;
      output: string;
      title?: string | null;
      file_path?: string | null;
      added_lines?: number | null;
      removed_lines?: number | null;
      diff?: string | null;
      duration_ms?: number | null;
    }
  | { kind: "notice"; id: string; text: string };

export interface LinkPendingInteraction {
  interaction_id: string;
  turn_id: string;
  kind: string;
  title: string;
  detail: string;
  questions: Array<{
    id: string;
    prompt: string;
    allow_multiple: boolean;
    options: Array<{ id: string; label: string }>;
  }>;
}

export interface SessionView {
  serial: number;
  seq: number;
  connection_id?: number;
  hydrated: boolean;
  before: number;
  synced_ms?: number;
  session_id: string;
  state: LinkSessionState;
  active_turn_id: string | null;
  items: LinkSessionItem[];
  pending_interactions: LinkPendingInteraction[];
  earlier: boolean;
  context_usage?: LinkContextUsage | null;
  mode?: AgentMode | string | null;
  file_changes?: LinkFileChange[];
  queued_turns?: LinkQueuedTurn[];
}

export interface LinkFileEntry {
  path: string;
  name: string;
  is_dir: boolean;
  size_bytes: number;
}

export interface LinkGitDiff {
  workspace_path: string;
  branch: string;
  status_lines: string[];
  diff: string;
  truncated: boolean;
}
