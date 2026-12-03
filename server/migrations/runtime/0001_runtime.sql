-- Resettable runtime database (runtime.sqlite3).
--
-- Everything here is derived working state: Conversation history, Runs, call
-- and trace history, and file-system CAS metadata. "Reset runtime" moves this
-- database and the `objects/` tree beside it, and starts fresh; the config
-- database is never touched.
--
-- Baseline schema for the 2.0 storage generation. The 1.x migration chain is
-- deliberately absent, `conversation_revisions` / `revision_messages` are gone,
-- and there is no `blobs.data` or `blob_edges`: immutable payloads live outside
-- SQLite as SHA-256 objects (see `storage::cas`).

PRAGMA foreign_keys = ON;

-- One row per Cursor Conversation. `message_count` / `payload_bytes` /
-- `run_count` are maintained transactionally so list views and cleanup previews
-- never have to scan `messages` or parse JSON payloads.
CREATE TABLE conversations (
    conversation_id TEXT PRIMARY KEY,
    current_checkpoint_id INTEGER,
    updated_at_ms INTEGER NOT NULL,
    pinned INTEGER NOT NULL DEFAULT 0 CHECK(pinned IN (0, 1)),
    message_count INTEGER NOT NULL DEFAULT 0 CHECK(message_count >= 0),
    payload_bytes INTEGER NOT NULL DEFAULT 0 CHECK(payload_bytes >= 0),
    run_count INTEGER NOT NULL DEFAULT 0 CHECK(run_count >= 0)
);

CREATE INDEX conversations_updated ON conversations(updated_at_ms);
CREATE INDEX conversations_pinned ON conversations(pinned, updated_at_ms);

CREATE TABLE messages (
    conversation_id TEXT NOT NULL,
    message_id TEXT NOT NULL,
    role TEXT NOT NULL,
    origin TEXT NOT NULL,
    payload_json TEXT NOT NULL,
    runtime_event_id TEXT,
    created_at_ms INTEGER NOT NULL,
    PRIMARY KEY (conversation_id, message_id),
    FOREIGN KEY (conversation_id) REFERENCES conversations(conversation_id)
);

CREATE UNIQUE INDEX messages_runtime_event
ON messages(conversation_id, runtime_event_id)
WHERE runtime_event_id IS NOT NULL;

CREATE TABLE conversation_checkpoints (
    checkpoint_id INTEGER PRIMARY KEY AUTOINCREMENT,
    conversation_id TEXT NOT NULL,
    parent_checkpoint_id INTEGER,
    state_digest BLOB NOT NULL CHECK(length(state_digest) = 32),
    created_at_ms INTEGER NOT NULL,
    UNIQUE (conversation_id, state_digest),
    FOREIGN KEY (conversation_id) REFERENCES conversations(conversation_id),
    FOREIGN KEY (parent_checkpoint_id) REFERENCES conversation_checkpoints(checkpoint_id)
        ON DELETE CASCADE
);

CREATE INDEX conversation_checkpoints_parent
ON conversation_checkpoints(conversation_id, parent_checkpoint_id);

CREATE TABLE checkpoint_messages (
    checkpoint_id INTEGER NOT NULL,
    ordinal INTEGER NOT NULL,
    conversation_id TEXT NOT NULL,
    message_id TEXT NOT NULL,
    PRIMARY KEY (checkpoint_id, ordinal),
    UNIQUE (checkpoint_id, message_id),
    FOREIGN KEY (checkpoint_id) REFERENCES conversation_checkpoints(checkpoint_id)
        ON DELETE CASCADE,
    FOREIGN KEY (conversation_id, message_id) REFERENCES messages(conversation_id, message_id)
);

CREATE TABLE runs (
    run_id TEXT PRIMARY KEY,
    conversation_id TEXT NOT NULL,
    base_checkpoint_id INTEGER NOT NULL,
    head_checkpoint_id INTEGER NOT NULL,
    parent_run_id TEXT,
    parent_tool_call_id TEXT,
    run_kind TEXT NOT NULL,
    subagent_kind TEXT,
    status TEXT NOT NULL,
    provider_call_index INTEGER NOT NULL DEFAULT -1,
    turn_usage_json TEXT NOT NULL DEFAULT 'null',
    failure_category TEXT,
    failure_summary TEXT,
    cursor_request_id TEXT,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL,
    FOREIGN KEY (conversation_id) REFERENCES conversations(conversation_id),
    FOREIGN KEY (base_checkpoint_id) REFERENCES conversation_checkpoints(checkpoint_id),
    FOREIGN KEY (head_checkpoint_id) REFERENCES conversation_checkpoints(checkpoint_id)
);

CREATE INDEX runs_conversation_status ON runs(conversation_id, status);
CREATE INDEX idx_runs_cursor_request_active
ON runs(cursor_request_id, status, created_at_ms DESC);

CREATE TABLE tool_rounds (
    round_id TEXT PRIMARY KEY,
    run_id TEXT NOT NULL,
    base_checkpoint_id INTEGER NOT NULL,
    assistant_json TEXT NOT NULL,
    status TEXT NOT NULL,
    version INTEGER NOT NULL DEFAULT 0,
    next_completion_seq INTEGER NOT NULL DEFAULT 0,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL,
    FOREIGN KEY (run_id) REFERENCES runs(run_id),
    FOREIGN KEY (base_checkpoint_id) REFERENCES conversation_checkpoints(checkpoint_id)
);

CREATE INDEX tool_rounds_run_status ON tool_rounds(run_id, status);

CREATE TABLE tool_round_calls (
    round_id TEXT NOT NULL,
    call_index INTEGER NOT NULL,
    call_id TEXT NOT NULL,
    model_call_id TEXT NOT NULL,
    name TEXT NOT NULL,
    arguments_json TEXT NOT NULL,
    status TEXT NOT NULL,
    completion_seq INTEGER,
    result_is_error INTEGER,
    argument_error TEXT,
    committed_checkpoint_id INTEGER,
    completed_at_ms INTEGER,
    PRIMARY KEY (round_id, call_index),
    UNIQUE (round_id, call_id),
    UNIQUE (round_id, completion_seq),
    FOREIGN KEY (round_id) REFERENCES tool_rounds(round_id),
    FOREIGN KEY (committed_checkpoint_id) REFERENCES conversation_checkpoints(checkpoint_id)
);

CREATE TABLE input_anchors (
    conversation_id TEXT NOT NULL,
    input_id TEXT NOT NULL,
    base_checkpoint_id INTEGER NOT NULL,
    created_at_ms INTEGER NOT NULL,
    PRIMARY KEY (conversation_id, input_id),
    FOREIGN KEY (conversation_id) REFERENCES conversations(conversation_id),
    FOREIGN KEY (base_checkpoint_id) REFERENCES conversation_checkpoints(checkpoint_id)
);

-- Explicit ownership record replacing the old `conversations.active_run_id`
-- cycle. Startup clears every row because no Run survives a restart.
CREATE TABLE conversation_leases (
    conversation_id TEXT PRIMARY KEY,
    run_id TEXT NOT NULL,
    owner_id TEXT NOT NULL,
    heartbeat_at_ms INTEGER NOT NULL,
    expires_at_ms INTEGER NOT NULL,
    FOREIGN KEY (conversation_id) REFERENCES conversations(conversation_id)
);

CREATE INDEX conversation_leases_run ON conversation_leases(run_id);

CREATE TABLE cas_objects (
    digest BLOB PRIMARY KEY CHECK(length(digest) = 32),
    kind TEXT NOT NULL CHECK(kind IN ('image', 'trace', 'cache')),
    byte_count INTEGER NOT NULL CHECK(byte_count >= 0),
    created_at_ms INTEGER NOT NULL,
    state TEXT NOT NULL DEFAULT 'live' CHECK(state IN ('live', 'deleting'))
);

CREATE INDEX cas_objects_created ON cas_objects(created_at_ms);
CREATE INDEX cas_objects_state ON cas_objects(state);

-- Diagnostic traces. Payloads are CAS objects referenced by
-- `cursor_run_trace_artifacts`; only the summary counters live here.
CREATE TABLE cursor_run_traces (
    request_id TEXT PRIMARY KEY,
    conversation_id TEXT,
    route TEXT NOT NULL CHECK(route IN ('local_byok', 'cursor_official')),
    model_id TEXT,
    status TEXT NOT NULL,
    request_bytes INTEGER NOT NULL DEFAULT 0,
    response_bytes INTEGER NOT NULL DEFAULT 0,
    response_event_count INTEGER NOT NULL DEFAULT 0,
    http_status INTEGER,
    received_at_ms INTEGER NOT NULL,
    first_response_at_ms INTEGER,
    finished_at_ms INTEGER,
    error_message TEXT
);

CREATE INDEX cursor_run_traces_received ON cursor_run_traces(received_at_ms DESC);

CREATE TABLE cursor_run_trace_artifacts (
    request_id TEXT NOT NULL,
    seq INTEGER NOT NULL,
    artifact_type TEXT NOT NULL,
    source TEXT NOT NULL CHECK(source IN ('cursor_client', 'byok_server', 'cursor_official')),
    digest BLOB NOT NULL CHECK(length(digest) = 32),
    metadata_json TEXT NOT NULL DEFAULT '{}',
    created_at_ms INTEGER NOT NULL,
    PRIMARY KEY(request_id, seq),
    FOREIGN KEY(request_id) REFERENCES cursor_run_traces(request_id) ON DELETE CASCADE,
    FOREIGN KEY(digest) REFERENCES cas_objects(digest)
);

-- Typed owner references for image objects embedded in Message payloads.
-- Written in the same transaction as the Message, so GC never has to parse
-- JSON to decide whether an object is reachable.
CREATE TABLE message_attachments (
    conversation_id TEXT NOT NULL,
    message_id TEXT NOT NULL,
    digest BLOB NOT NULL CHECK(length(digest) = 32),
    PRIMARY KEY (conversation_id, message_id, digest),
    FOREIGN KEY (conversation_id, message_id)
        REFERENCES messages(conversation_id, message_id) ON DELETE CASCADE,
    FOREIGN KEY (digest) REFERENCES cas_objects(digest)
);

CREATE INDEX message_attachments_digest ON message_attachments(digest);

CREATE TABLE llm_calls (
    call_id TEXT PRIMARY KEY,
    run_id TEXT NOT NULL,
    conversation_id TEXT NOT NULL,
    provider_call_index INTEGER NOT NULL,
    model_hash TEXT,
    provider_type TEXT NOT NULL,
    provider_url TEXT NOT NULL,
    request_type TEXT NOT NULL,
    request_url TEXT NOT NULL,
    model_id TEXT NOT NULL,
    display_name TEXT NOT NULL,
    status TEXT NOT NULL,
    finish_reason TEXT,
    created_at_ms INTEGER NOT NULL,
    request_started_at_ms INTEGER,
    response_headers_at_ms INTEGER,
    first_event_at_ms INTEGER,
    first_text_at_ms INTEGER,
    finished_at_ms INTEGER,
    queue_ms INTEGER,
    ttfb_ms INTEGER,
    ttft_ms INTEGER,
    duration_ms INTEGER,
    input_tokens INTEGER,
    output_tokens INTEGER,
    total_tokens INTEGER,
    cache_read_tokens INTEGER,
    cache_write_tokens INTEGER,
    reasoning_tokens INTEGER,
    usage_json TEXT,
    message_count INTEGER NOT NULL,
    tool_count INTEGER NOT NULL,
    request_bytes INTEGER,
    response_bytes INTEGER NOT NULL DEFAULT 0,
    stream_event_count INTEGER NOT NULL DEFAULT 0,
    http_status INTEGER,
    error_kind TEXT,
    error_message TEXT,
    detailed INTEGER NOT NULL,
    reasoning_effort TEXT,
    fast INTEGER NOT NULL DEFAULT 0 CHECK (fast IN (0, 1)),
    first_valid_response_at_ms INTEGER,
    ttfr_ms INTEGER
);

CREATE INDEX llm_calls_created ON llm_calls(created_at_ms DESC);
CREATE INDEX llm_calls_run ON llm_calls(run_id, provider_call_index);
CREATE INDEX llm_calls_model ON llm_calls(model_hash, created_at_ms DESC);

CREATE TABLE llm_call_requests (
    call_id TEXT PRIMARY KEY,
    headers_json TEXT NOT NULL,
    body_json TEXT NOT NULL,
    byte_count INTEGER NOT NULL,
    FOREIGN KEY(call_id) REFERENCES llm_calls(call_id) ON DELETE CASCADE
);

CREATE TABLE llm_call_response_chunks (
    call_id TEXT NOT NULL,
    seq INTEGER NOT NULL,
    received_offset_ms INTEGER NOT NULL,
    data BLOB NOT NULL,
    byte_count INTEGER NOT NULL,
    PRIMARY KEY(call_id, seq),
    FOREIGN KEY(call_id) REFERENCES llm_calls(call_id) ON DELETE CASCADE
);

-- Audit trail for automatic and manual cleanup. One row per action so the UI
-- can distinguish logical rows removed from bytes actually returned.
CREATE TABLE storage_events (
    event_id INTEGER PRIMARY KEY AUTOINCREMENT,
    at_ms INTEGER NOT NULL,
    trigger TEXT NOT NULL CHECK(trigger IN ('automatic', 'manual', 'startup')),
    action TEXT NOT NULL,
    category TEXT NOT NULL,
    bytes INTEGER NOT NULL DEFAULT 0,
    detail_json TEXT NOT NULL DEFAULT '{}'
);

CREATE INDEX storage_events_at ON storage_events(at_ms DESC);
