-- Application administrators never join registration data to remote tables.
-- Production provisions the schema for remote_app without database CREATE.
DO $$ BEGIN
 IF to_regnamespace('site') IS NULL THEN
  CREATE SCHEMA site;
 END IF;
END $$;
REVOKE ALL ON SCHEMA site FROM PUBLIC;
CREATE TABLE site.members (
 ref uuid PRIMARY KEY DEFAULT gen_random_uuid(),
 issuer text NOT NULL, subject text NOT NULL, UNIQUE(issuer,subject),
 email text NOT NULL, verified boolean NOT NULL, registered timestamptz NOT NULL,
 snapshot uuid NOT NULL, missing_since timestamptz,
 banned_until timestamptz, reason text, login_after bigint NOT NULL DEFAULT 0,
 version bigint NOT NULL DEFAULT 1
);
CREATE INDEX member_mail ON site.members(lower(email));
CREATE TABLE site.settings (
 singleton boolean PRIMARY KEY DEFAULT true CHECK(singleton),
 revision bigint NOT NULL DEFAULT 1, synced timestamptz, admission_until timestamptz,
 maintenance boolean NOT NULL DEFAULT false, stopped boolean NOT NULL DEFAULT false,
 login_after bigint NOT NULL DEFAULT 0, max_hours integer NOT NULL DEFAULT 720 CHECK(max_hours BETWEEN 1 AND 720),
 announcement text NOT NULL DEFAULT '', title text NOT NULL DEFAULT 'CR BYOK'
);
INSERT INTO site.settings DEFAULT VALUES;
CREATE VIEW site.directory AS SELECT ref,left(email,1)||'***@'||split_part(email,'@',2) AS masked,
 verified,registered,coalesce(banned_until>now(),false) AS banned,
 CASE WHEN banned_until>now() THEN reason END AS reason,version
 FROM site.members WHERE missing_since IS NULL;
CREATE VIEW site.health AS SELECT coalesce(synced>now()-interval '5 minutes',false) AS fresh,
 revision,maintenance,stopped,admission_until IS NULL AS accepting,max_hours,announcement,title FROM site.settings;
CREATE TABLE site.staff (
 ref uuid PRIMARY KEY DEFAULT gen_random_uuid(), issuer text NOT NULL,subject text NOT NULL,UNIQUE(issuer,subject),
 role text NOT NULL CHECK(role IN ('owner','admin','support','auditor')),
 enabled boolean NOT NULL DEFAULT true, version bigint NOT NULL DEFAULT 1,
 login_after bigint NOT NULL DEFAULT 0
);
CREATE TABLE site.sessions (
 digest bytea PRIMARY KEY CHECK(octet_length(digest)=32), staff uuid NOT NULL REFERENCES site.staff,
 version bigint NOT NULL,auth_time bigint NOT NULL, idle_until timestamptz NOT NULL,
 expires_at timestamptz NOT NULL DEFAULT now()+interval '8 hours'
);
CREATE TABLE site.requests (
 ref uuid PRIMARY KEY, staff uuid NOT NULL REFERENCES site.staff, version bigint NOT NULL,
 action text NOT NULL CHECK(action IN ('ban','unban','sign_out','stop','resume','maintenance','normal','close_admission','open_admission','sign_out_all','session_limit','announcement')),
 target uuid, expected bigint NOT NULL, reason text NOT NULL CHECK(reason IN ('abuse','security','appeal','maintenance')),
 amount int NOT NULL DEFAULT 0, message text NOT NULL DEFAULT '',
 status text NOT NULL CHECK(status IN ('pending','queued','applied','conflict')),
 reviewer uuid REFERENCES site.staff, reviewer_version bigint, CHECK(reviewer IS DISTINCT FROM staff),
 created timestamptz NOT NULL DEFAULT clock_timestamp(),
 CHECK((target IS NOT NULL)=(action IN ('ban','unban','sign_out')))
);
CREATE INDEX pending_site_commands ON site.requests(created) WHERE status='queued';
CREATE TABLE site.audit (
 ref uuid PRIMARY KEY DEFAULT gen_random_uuid(),actor uuid NOT NULL, role text NOT NULL, action text NOT NULL,
 target uuid,reason text, request uuid, result text NOT NULL,at timestamptz NOT NULL DEFAULT clock_timestamp()
);
CREATE INDEX site_audit_time ON site.audit(at DESC);
-- Execute after an audited lookup. Each call reveals at most one matching address.
CREATE FUNCTION site.reveal(who uuid, target_member uuid, why text)
RETURNS text LANGUAGE plpgsql SECURITY DEFINER SET search_path=pg_catalog,site AS $$
DECLARE addr text; actor_role text;
BEGIN
 SELECT role INTO STRICT actor_role FROM site.staff WHERE ref=who AND enabled AND role IN ('owner','admin');
 IF why IS NULL OR why NOT IN ('abuse','security','appeal') THEN RAISE EXCEPTION 'invalid reason'; END IF;
 SELECT email INTO STRICT addr FROM site.members WHERE ref=target_member AND missing_since IS NULL;
 INSERT INTO site.audit(actor,role,action,target,reason,result) VALUES(who,actor_role,'email',target_member,why,'viewed');
 RETURN addr;
END $$;
CREATE FUNCTION site.lookup(address text) RETURNS SETOF uuid LANGUAGE sql STABLE SECURITY DEFINER
 SET search_path=pg_catalog,site AS $$ SELECT ref FROM site.members WHERE lower(email)=lower(address) AND missing_since IS NULL $$;
REVOKE ALL ON ALL FUNCTIONS IN SCHEMA site FROM PUBLIC;

-- Unconfigured installations have no admission restriction. A closed directory
-- cannot grant access to an unknown identity, even while reconciliation is late.
CREATE FUNCTION site.permitted(provider text, principal text, authenticated bigint, remote_access boolean)
RETURNS boolean LANGUAGE sql STABLE AS $$
 SELECT coalesce(m.banned_until<=now(),true) AND m.missing_since IS NULL
 AND (s.admission_until IS NULL OR m.registered<=s.admission_until)
 AND (NOT remote_access OR (NOT s.maintenance AND NOT s.stopped))
 AND (authenticated IS NULL OR (authenticated>greatest(s.login_after,coalesce(m.login_after,0))
 AND authenticated>extract(epoch FROM now())-s.max_hours*3600))
 FROM site.settings s LEFT JOIN site.members m ON m.issuer=provider AND m.subject=principal
$$;
REVOKE ALL ON FUNCTION site.permitted FROM PUBLIC;
ALTER VIEW live_links RENAME TO authorized_links;
CREATE VIEW live_links AS SELECT l.* FROM authorized_links l
 JOIN accounts a ON a.id=l.account_id JOIN web_sessions w ON w.id_digest=l.session_digest
 WHERE site.permitted(a.issuer,a.subject,w.auth_time,true);
