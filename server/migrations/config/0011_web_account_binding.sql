-- An invitation is not proof of account ownership. Never inherit consent.
DELETE FROM service_settings WHERE setting_key='remote_web_origin';
DROP TABLE remote_web_devices;
CREATE TABLE remote_web_binding (
    singleton INTEGER PRIMARY KEY CHECK(singleton=1),
    binding_id TEXT NOT NULL UNIQUE,
    account_id TEXT NOT NULL,
    issuer TEXT NOT NULL,
    origin TEXT NOT NULL,
    desktop_id TEXT NOT NULL,
    label TEXT NOT NULL,
    trust_public_key BLOB NOT NULL CHECK(length(trust_public_key)=32),
    trust_epoch INTEGER NOT NULL CHECK(trust_epoch>0),
    public_proof BLOB NOT NULL CHECK(length(public_proof)=64),
    state TEXT NOT NULL CHECK(state IN ('pending','active','paused')),
    consent_at INTEGER NOT NULL,
    grant_json TEXT NOT NULL CHECK(json_valid(grant_json)),
    policy_version INTEGER NOT NULL CHECK(policy_version>0)
);
CREATE TABLE remote_web_revocations (
    binding_id TEXT PRIMARY KEY NOT NULL,
    origin TEXT NOT NULL
);
