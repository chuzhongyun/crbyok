-- Persisted background storage jobs and conversation-message cleanup index.
--
-- Moving `checkpoint_messages_conversation` here eliminates all maintenance-time
-- DDL from `storage::maintenance`.

CREATE INDEX IF NOT EXISTS checkpoint_messages_conversation
ON checkpoint_messages(conversation_id);

CREATE TABLE storage_jobs (
    job_id TEXT PRIMARY KEY,
    kind TEXT NOT NULL CHECK(kind IN ('cleanup', 'maintain', 'verify', 'reset_runtime')),
    status TEXT NOT NULL CHECK(status IN ('pending', 'running', 'succeeded', 'failed', 'cancelled')),
    progress_percent INTEGER NOT NULL DEFAULT 0 CHECK(progress_percent BETWEEN 0 AND 100),
    summary TEXT NOT NULL DEFAULT '',
    result_json TEXT,
    error_message TEXT,
    created_at_ms INTEGER NOT NULL,
    started_at_ms INTEGER,
    finished_at_ms INTEGER
);

CREATE INDEX storage_jobs_created ON storage_jobs(created_at_ms DESC);
