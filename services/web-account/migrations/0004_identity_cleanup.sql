-- Only a committed account deletion can enqueue a provider deletion.
-- Keep the subject tombstone to reject stale logins, even after delivery.
ALTER TABLE accounts ADD COLUMN identity_removed_at timestamptz;
CREATE INDEX pending_identity_cleanup ON accounts(issuer,id)
    WHERE state='deleted' AND identity_removed_at IS NULL;
