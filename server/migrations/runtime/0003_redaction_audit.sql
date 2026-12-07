-- Store privacy redaction audit summary metadata (never raw secrets) on LLM calls.
ALTER TABLE llm_calls ADD COLUMN redaction_json TEXT;
