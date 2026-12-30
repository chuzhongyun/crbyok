-- Paired native mobile devices for CR BYOK remote control.
-- Only Ed25519 public device IDs and non-secret metadata live here; the
-- desktop private key and notification channel secrets live in `vault.enc`.

CREATE TABLE remote_devices (
    device_id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    platform TEXT NOT NULL CHECK(platform IN ('ios', 'android', 'desktop', 'other')),
    paired_at_ms INTEGER NOT NULL,
    last_seen_ms INTEGER,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL
);

CREATE INDEX remote_devices_paired_at ON remote_devices(paired_at_ms DESC);
