-- Per-turn object reclamation checks for trace owners by digest.
CREATE INDEX cursor_run_trace_artifacts_digest ON cursor_run_trace_artifacts(digest);
