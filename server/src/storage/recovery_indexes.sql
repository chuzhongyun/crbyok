CREATE INDEX IF NOT EXISTS runs_running ON runs(status) WHERE status='running';
CREATE INDEX IF NOT EXISTS calls_running ON llm_calls(status) WHERE status='running';
CREATE INDEX IF NOT EXISTS rounds_pending ON tool_rounds(status) WHERE status='pending';
CREATE INDEX IF NOT EXISTS tools_pending ON tool_round_calls(status) WHERE status='pending';
CREATE INDEX IF NOT EXISTS jobs_unfinished ON storage_jobs(status) WHERE status IN ('pending', 'running');
