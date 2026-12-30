-- Account signatures and desktop grants have distinct issuers.
ALTER TABLE browsers ADD COLUMN scope text NOT NULL DEFAULT 'account',
    ALTER COLUMN proof DROP NOT NULL,
    ADD CONSTRAINT browser_scope CHECK (
        (scope='account' AND proof IS NOT NULL) OR
        (scope='per_binding' AND proof IS NULL));
ALTER TABLE browsers ADD UNIQUE(account_id,id,scope);
ALTER TABLE bindings ADD COLUMN browser_grant_v1 boolean NOT NULL DEFAULT false;

CREATE TABLE browser_requests (
    id uuid PRIMARY KEY,
    account_id uuid NOT NULL,
    binding_id uuid NOT NULL,
    session_digest bytea NOT NULL,
    browser_id uuid NOT NULL,
    label text NOT NULL CHECK (length(trim(label)) BETWEEN 1 AND 64),
    noise bytea NOT NULL CHECK(octet_length(noise)=32),
    signing bytea NOT NULL CHECK(octet_length(signing)=32),
    nonce bytea NOT NULL CHECK(octet_length(nonce)=32),
    generation bigint NOT NULL,
    policy_version bigint NOT NULL,
    trust_epoch bigint NOT NULL,
    expires_ms bigint NOT NULL,
    state text NOT NULL DEFAULT 'pending' CHECK (state IN ('pending','approved','rejected','cancelled','expired','consumed')),
    proof bytea CHECK(octet_length(proof)=64),
    decision bytea CHECK(octet_length(decision)=64),
    FOREIGN KEY(account_id,binding_id) REFERENCES bindings(account_id,id) ON DELETE CASCADE,
    FOREIGN KEY(account_id,session_digest) REFERENCES web_sessions(account_id,id_digest) ON UPDATE CASCADE ON DELETE CASCADE,
    CHECK(state NOT IN ('approved','consumed') OR (proof IS NOT NULL AND decision IS NOT NULL))
);
CREATE UNIQUE INDEX one_live_request ON browser_requests(account_id,binding_id,browser_id) WHERE state IN ('pending','approved');
CREATE INDEX request_expiry ON browser_requests(expires_ms);
CREATE TABLE browser_grants (
    id uuid PRIMARY KEY,
    account_id uuid NOT NULL,
    binding_id uuid NOT NULL,
    browser_id uuid NOT NULL,
    scope text NOT NULL DEFAULT 'per_binding' CHECK(scope='per_binding'),
    trust_epoch bigint NOT NULL,
    proof bytea NOT NULL CHECK(octet_length(proof)=64),
    approved_at timestamptz NOT NULL DEFAULT now(),
    revoked_at timestamptz,
    FOREIGN KEY(account_id,binding_id) REFERENCES bindings(account_id,id) ON DELETE CASCADE,
    FOREIGN KEY(account_id,browser_id,scope) REFERENCES browsers(account_id,id,scope) ON DELETE CASCADE,
    UNIQUE(account_id,browser_id,binding_id,id)
);
CREATE UNIQUE INDEX one_live_grant ON browser_grants(account_id,browser_id,binding_id) WHERE revoked_at IS NULL;
DROP VIEW live_links;
ALTER TABLE connections ADD COLUMN grant_id uuid,
    ADD FOREIGN KEY(account_id,browser_id,binding_id,grant_id)
       REFERENCES browser_grants(account_id,browser_id,binding_id,id) ON DELETE CASCADE;
CREATE VIEW live_links AS
SELECT c.*,d.signing AS owner,d.noise AS desktop_noise,d.proof AS desktop_proof,
       b.signing AS browser_signing,b.noise AS browser_noise,b.scope AS browser_scope,
       CASE WHEN b.scope='account' THEN b.proof ELSE
         (SELECT g.proof FROM browser_grants g WHERE g.id=c.grant_id) END AS browser_proof,b.label AS browser_label
FROM connections c
JOIN accounts a ON a.id=c.account_id AND a.state='active' AND a.trust_epoch=c.trust_epoch
JOIN web_sessions s ON s.id_digest=c.session_digest AND s.session_epoch=a.session_epoch
    AND s.browser_id=c.browser_id AND s.idle_until>now() AND s.expires_at>now()
JOIN bindings d ON d.id=c.binding_id AND d.revoked_at IS NULL AND NOT d.paused
    AND d.trust_epoch=c.trust_epoch AND d.generation=c.generation AND d.policy_version=c.policy_version
    AND d.last_seen>now()-interval '10 seconds'
JOIN browsers b ON b.id=c.browser_id AND b.revoked_at IS NULL AND b.trust_epoch=c.trust_epoch
WHERE c.expires_at>now() AND (
  (b.scope='account' AND c.grant_id IS NULL) OR
  (b.scope='per_binding' AND d.browser_grant_v1 AND EXISTS (
    SELECT 1 FROM browser_grants g WHERE g.id=c.grant_id
    AND g.trust_epoch=a.trust_epoch AND g.revoked_at IS NULL
  ))
);

-- Rotating a session after adding a second grant preserves existing links.
ALTER TABLE connections DROP CONSTRAINT connections_account_id_session_digest_fkey,
  ADD FOREIGN KEY(account_id,session_digest) REFERENCES web_sessions(account_id,id_digest)
    ON DELETE CASCADE ON UPDATE CASCADE;
