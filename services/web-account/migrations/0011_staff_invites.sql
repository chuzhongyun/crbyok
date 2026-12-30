-- Only the worker can resolve an invitation to a new Keycloak subject.
CREATE TABLE site.invites (
 ref uuid PRIMARY KEY DEFAULT gen_random_uuid(), email text NOT NULL, role text NOT NULL CHECK(role IN ('owner','admin','support','auditor')),
 creator uuid REFERENCES site.staff, creator_version bigint, kind text NOT NULL CHECK(kind IN ('init','recover','invite')),
 CHECK((kind='invite')=(creator IS NOT NULL AND creator_version IS NOT NULL AND role<>'owner')),
 expires_at timestamptz NOT NULL DEFAULT now()+interval '30 minutes',
 issuer text, subject text, delivered boolean NOT NULL DEFAULT false, consumed boolean NOT NULL DEFAULT false,
 next_attempt timestamptz NOT NULL DEFAULT now(), created timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX unique_invite_subject ON site.invites(issuer,subject);
CREATE FUNCTION site.activate(invite_issuer text,invite_sub text,verified_address text,authenticated bigint)
RETURNS boolean LANGUAGE plpgsql SECURITY DEFINER SET search_path=pg_catalog,site AS $$
DECLARE invitation site.invites; person uuid;
BEGIN
 SELECT * INTO invitation FROM site.invites
 WHERE issuer=invite_issuer AND subject=invite_sub AND lower(email)=lower(verified_address)
 AND delivered AND NOT consumed AND expires_at>now() AND created<=to_timestamp(authenticated+1) FOR UPDATE;
 IF NOT FOUND THEN RETURN false; END IF;
 IF invitation.kind='invite' THEN
   PERFORM 1 FROM site.staff WHERE ref=invitation.creator AND version=invitation.creator_version AND role='owner' AND enabled FOR SHARE;
   IF NOT FOUND THEN RETURN false; END IF;
 ELSE
   PERFORM 1 FROM site.settings FOR UPDATE;
   IF invitation.kind='init' AND EXISTS(SELECT FROM site.staff WHERE role='owner') THEN RETURN false; END IF;
   IF invitation.kind='recover' THEN
     UPDATE site.staff SET enabled=false,version=version+1;
     DELETE FROM site.sessions;
     UPDATE site.invites SET consumed=true,email='' WHERE NOT consumed AND ref<>invitation.ref;
   END IF;
 END IF;
 INSERT INTO site.staff(issuer,subject,role) VALUES(invite_issuer,invite_sub,invitation.role) RETURNING ref INTO person;
 UPDATE site.invites SET consumed=true,email='' WHERE ref=invitation.ref;
 INSERT INTO site.audit(actor,role,action,request,result) VALUES(person,invitation.role,invitation.kind,invitation.ref,'activated');
 RETURN true;
END $$;
REVOKE ALL ON FUNCTION site.activate FROM PUBLIC;
