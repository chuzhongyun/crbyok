ALTER TABLE site.settings ADD COLUMN staff_synced timestamptz;
CREATE VIEW site.staff_health AS SELECT coalesce(staff_synced>now()-interval '12 seconds',false) AS ready FROM site.settings;
CREATE FUNCTION site.active_role(person uuid, ver bigint, authenticated bigint) RETURNS text
LANGUAGE sql VOLATILE SECURITY DEFINER SET search_path=pg_catalog,site AS $$
 SELECT role FROM site.staff WHERE ref=person AND enabled AND version=ver AND authenticated>login_after FOR SHARE
$$;
REVOKE ALL ON FUNCTION site.active_role FROM PUBLIC;
CREATE TABLE site.cases (
 ref uuid PRIMARY KEY DEFAULT gen_random_uuid(), member uuid NOT NULL REFERENCES site.members,
 reason text NOT NULL CHECK(reason IN ('appeal','privacy','security')),
 decision text CHECK(decision IN ('review','upheld','accepted','contact')),
 version bigint NOT NULL DEFAULT 1, created timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX open_case ON site.cases(member,reason) WHERE decision IS NULL OR decision='review';
