-- Short-lived, single-purpose capability. Never valid as a remote session.
CREATE TABLE site.case_sessions (
 digest bytea PRIMARY KEY CHECK(octet_length(digest)=32),
 member uuid NOT NULL REFERENCES site.members,
 expires timestamptz NOT NULL DEFAULT now()+interval '5 minutes'
);
CREATE INDEX expired_case_sessions ON site.case_sessions(expires);
