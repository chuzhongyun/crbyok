CREATE TABLE accounts (
    id uuid PRIMARY KEY,
    issuer text NOT NULL,
    subject text NOT NULL,
    state text NOT NULL DEFAULT 'active' CHECK (state IN ('active','frozen','deleted')),
    trust_public_key bytea CHECK (octet_length(trust_public_key)=32),
    trust_epoch bigint NOT NULL DEFAULT 1 CHECK (trust_epoch>0),
    session_epoch bigint NOT NULL DEFAULT 1 CHECK (session_epoch>0),
    login_after bigint NOT NULL DEFAULT 0,
    UNIQUE(issuer,subject)
);

CREATE TABLE browsers (
    id uuid PRIMARY KEY,
    account_id uuid NOT NULL REFERENCES accounts ON DELETE CASCADE,
    trust_epoch bigint NOT NULL,
    noise bytea NOT NULL UNIQUE CHECK (octet_length(noise)=32),
    signing bytea NOT NULL UNIQUE CHECK (octet_length(signing)=32),
    proof bytea NOT NULL CHECK (octet_length(proof)=64),
    label text NOT NULL CHECK (length(trim(label)) BETWEEN 1 AND 64),
    added_at timestamptz NOT NULL DEFAULT now(),
    last_seen timestamptz NOT NULL DEFAULT now(),
    revoked_at timestamptz,
    UNIQUE(account_id,id)
);

CREATE TABLE bindings (
    id uuid PRIMARY KEY,
    account_id uuid NOT NULL REFERENCES accounts ON DELETE CASCADE,
    trust_epoch bigint NOT NULL,
    noise bytea NOT NULL UNIQUE CHECK (octet_length(noise)=32),
    signing bytea NOT NULL UNIQUE CHECK (octet_length(signing)=32),
    proof bytea NOT NULL CHECK (octet_length(proof)=64),
    label text NOT NULL CHECK (length(trim(label)) BETWEEN 1 AND 64),
    credential_digest bytea UNIQUE CHECK (octet_length(credential_digest)=32),
    revoke_digest bytea UNIQUE CHECK (octet_length(revoke_digest)=32),
    generation bigint NOT NULL DEFAULT 0,
    policy_version bigint NOT NULL DEFAULT 1 CHECK (policy_version>0),
    paused boolean NOT NULL DEFAULT false,
    last_seen timestamptz,
    revoked_at timestamptz,
    UNIQUE(account_id,id),
    CHECK ((revoked_at IS NULL) = (credential_digest IS NOT NULL AND revoke_digest IS NOT NULL))
);

CREATE TABLE web_sessions (
    id_digest bytea PRIMARY KEY CHECK (octet_length(id_digest)=32),
    account_id uuid NOT NULL REFERENCES accounts ON DELETE CASCADE,
    browser_id uuid,
    session_epoch bigint NOT NULL,
    auth_time bigint NOT NULL,
    remembered boolean NOT NULL,
    idle_until timestamptz NOT NULL,
    expires_at timestamptz NOT NULL,
    FOREIGN KEY (account_id,browser_id) REFERENCES browsers(account_id,id),
    UNIQUE(account_id,id_digest)
);
CREATE INDEX web_sessions_expiry ON web_sessions(idle_until);

CREATE TABLE challenges (
    id uuid PRIMARY KEY,
    account_id uuid NOT NULL REFERENCES accounts ON DELETE CASCADE,
    session_digest bytea,
    desktop boolean NOT NULL,
    nonce bytea NOT NULL CHECK(octet_length(nonce)=32),
    expires_at timestamptz NOT NULL DEFAULT now()+interval '5 minutes',
    FOREIGN KEY(account_id,session_digest) REFERENCES web_sessions(account_id,id_digest) ON DELETE CASCADE,
    CHECK (desktop = (session_digest IS NULL))
);
CREATE INDEX challenge_expiry ON challenges(expires_at);

CREATE TABLE security_events (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    account_id uuid NOT NULL REFERENCES accounts ON DELETE CASCADE,
    kind text NOT NULL,
    device_id uuid,
    occurred_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX events_by_account ON security_events(account_id,id DESC);
CREATE TABLE identity_events (
    event_id text PRIMARY KEY,
    received_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE connections (
    id uuid PRIMARY KEY,
    account_id uuid NOT NULL,
    session_digest bytea NOT NULL,
    browser_id uuid NOT NULL,
    binding_id uuid NOT NULL,
    trust_epoch bigint NOT NULL,
    policy_version bigint NOT NULL,
    generation bigint NOT NULL,
    route text UNIQUE,
    ready boolean NOT NULL DEFAULT false,
    expires_at timestamptz NOT NULL DEFAULT now()+interval '30 seconds',
    FOREIGN KEY(account_id,session_digest) REFERENCES web_sessions(account_id,id_digest) ON DELETE CASCADE,
    FOREIGN KEY(account_id,browser_id) REFERENCES browsers(account_id,id) ON DELETE CASCADE,
    FOREIGN KEY(account_id,binding_id) REFERENCES bindings(account_id,id) ON DELETE CASCADE
);
CREATE INDEX live_connections ON connections(account_id,binding_id);
CREATE INDEX connection_expiry ON connections(expires_at);

CREATE TABLE tickets (
    digest bytea PRIMARY KEY CHECK (octet_length(digest)=32),
    connection_id uuid NOT NULL REFERENCES connections ON DELETE CASCADE,
    desktop boolean NOT NULL,
    consumed_at timestamptz,
    expires_at timestamptz NOT NULL DEFAULT now()+interval '30 seconds',
    UNIQUE(connection_id,desktop)
);
