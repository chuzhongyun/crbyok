CREATE TABLE route_requests (
    id TEXT NOT NULL PRIMARY KEY,
    group_id TEXT NOT NULL,
    started_at_ms INTEGER NOT NULL,
    trace_json TEXT NOT NULL
);
CREATE INDEX route_requests_group ON route_requests(group_id,started_at_ms DESC);
ALTER TABLE llm_calls ADD COLUMN route_request_id TEXT;
CREATE TABLE route_bindings (
    group_id TEXT NOT NULL,
    scope TEXT NOT NULL,
    binding_key TEXT NOT NULL,
    model_id TEXT NOT NULL,
    destination TEXT NOT NULL,
    updated_at_ms INTEGER NOT NULL,
    PRIMARY KEY(group_id,scope,binding_key)
);
