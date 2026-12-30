-- Preserve the protocol observed at the Cursor ingress, independent of detailed logging.
ALTER TABLE runs ADD COLUMN cursor_http_version TEXT CHECK (cursor_http_version IN ('HTTP/1.1', 'HTTP/2'));
ALTER TABLE cursor_run_traces ADD COLUMN cursor_http_version TEXT CHECK (cursor_http_version IN ('HTTP/1.1', 'HTTP/2'));
