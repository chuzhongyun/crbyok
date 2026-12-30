-- Replayed provider events must not freeze identities created after the event.
ALTER TABLE accounts ADD COLUMN created_at timestamptz NOT NULL DEFAULT now();
