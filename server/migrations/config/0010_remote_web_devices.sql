-- Trusted browser public identities only. Invitation proofs and temporary
-- grants are never persisted. The two desktop secrets live in the vault.
CREATE TABLE remote_web_devices (
    browser_id TEXT NOT NULL PRIMARY KEY CHECK(length(browser_id)=64 AND browser_id NOT GLOB '*[^0-9a-f]*'),
    desktop_id TEXT NOT NULL CHECK(length(desktop_id)=64 AND desktop_id NOT GLOB '*[^0-9a-f]*'),
    name TEXT NOT NULL CHECK(length(trim(name)) BETWEEN 1 AND 48),
    route_salt BLOB NOT NULL UNIQUE CHECK(length(route_salt)=32),
    grant_json TEXT NOT NULL CHECK(json_valid(grant_json)),
    created_at_ms INTEGER NOT NULL,
    last_used_ms INTEGER NOT NULL CHECK(last_used_ms >= created_at_ms),
    expires_at_ms INTEGER NOT NULL CHECK(expires_at_ms > last_used_ms),
    version INTEGER NOT NULL CHECK(version > 0)
);
