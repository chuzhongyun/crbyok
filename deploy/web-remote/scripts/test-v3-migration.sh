#!/usr/bin/env bash
# Create a disposable socket-only cluster. No production connection or credential is used.
set -euo pipefail
cd "$(dirname "$0")/../../.."
umask 077
zip=${1:?Pass the original V3 release ZIP}
work=$(mktemp -d /tmp/crbyok-migration.XXXXXX)
export CRBYOK_DATA_DIR="$work/data" PGHOST="$work" PGPORT=5454 PGUSER=postgres PGDATABASE=accounts
unset PGHOSTADDR PGSERVICE PGSERVICEFILE PGOPTIONS DATABASE_URL
cleanup(){
  if [[ -f "$work/db/postmaster.pid" ]];then pg_ctl -w -D "$work/db" stop;fi
  python3 -I -c 'import shutil,sys;shutil.rmtree(sys.argv[1])' "$work"
}
trap cleanup EXIT
python3 -I - "$zip" "$work" <<'PY'
from pathlib import Path
import sys,zipfile,hashlib
with zipfile.ZipFile(sys.argv[1]) as z:
    root="web-remote-baota/"
    manifest=z.read(root+"SHA256SUMS")
    assert hashlib.sha256(manifest).hexdigest()=="0276061ca0263387f7a66d20b572b4d24323c6e570cd9c8d4cc08c16cd60ade2"
    files=sorted(line[66:] for line in manifest.decode().splitlines() if "  bundle/services/web-account/migrations/" in line)
    assert len(files)==4
    with (Path(sys.argv[2])/"previous.sql").open("w") as out:
        print("CREATE TABLE _sqlx_migrations(version bigint primary key,description text not null,installed_on timestamptz not null default now(),success boolean not null,checksum bytea not null,execution_time bigint not null);",file=out)
        for n,path in enumerate(files,1):
            data=z.read(root+path)
            assert (hashlib.sha256(data).hexdigest()+"  "+path).encode() in manifest
            assert data==Path(path.removeprefix("bundle/")).read_bytes()
            print(data.decode(),file=out)
            print(f"INSERT INTO _sqlx_migrations(version,description,success,checksum,execution_time) VALUES({n},'V3',true,decode('{hashlib.sha384(data).hexdigest()}','hex'),1);",file=out)
PY
initdb -U postgres --no-locale --encoding UTF8 --auth-local=trust --auth-host=reject -D "$work/db" >/dev/null
pg_ctl -D "$work/db" -l "$work/postgres.log" -o "-c listen_addresses='' -k $work -p $PGPORT" -w start
createdb accounts
psql -Xq -v ON_ERROR_STOP=1 <<'SQL'
CREATE ROLE remote_app LOGIN;
GRANT USAGE,CREATE ON SCHEMA public TO remote_app;
CREATE ROLE remote_cleanup LOGIN;
SQL
psql -Xq -U remote_app -v ON_ERROR_STOP=1 -f "$work/previous.sql"
psql -Xq -U remote_app -v ON_ERROR_STOP=1 <<'SQL'
INSERT INTO accounts(id,issuer,subject,trust_public_key)
VALUES(gen_random_uuid(),'fixture','trusted',decode(repeat('42',32),'hex')),(gen_random_uuid(),'fixture','unknown',null);
INSERT INTO bindings(id,account_id,trust_epoch,noise,signing,proof,label,credential_digest,revoke_digest)
SELECT gen_random_uuid(),id,1,decode(repeat('01',32),'hex'),decode(repeat('02',32),'hex'),decode(repeat('03',64),'hex'),'test',decode(repeat('04',32),'hex'),decode(repeat('05',32),'hex')
FROM accounts WHERE subject='trusted';
INSERT INTO browsers(id,account_id,trust_epoch,noise,signing,proof,label,revoked_at)
SELECT gen_random_uuid(),id,1,decode(repeat(k,32),'hex'),decode(repeat(k,32),'hex'),decode(repeat('03',64),'hex'),k,CASE WHEN k='11' THEN now() END
FROM accounts CROSS JOIN (VALUES ('11'),('22')) AS v(k) WHERE subject='trusted';
SQL
pg_dump -Fc -f "$work/v3.dump"
createdb replay
pg_restore -d replay --exit-on-error "$work/v3.dump"
psql -Xq -v ON_ERROR_STOP=1 <<'SQL'
CREATE ROLE remote_console LOGIN;
CREATE ROLE remote_directory LOGIN;
CREATE SCHEMA IF NOT EXISTS site AUTHORIZATION remote_app;
SQL
export DATABASE_URL="postgresql://remote_app@localhost:$PGPORT/accounts?host=$PGHOST"
target/debug/web-account migrate || { grep ERROR "$work/postgres.log";exit 1; }
target/debug/web-account migrate || { grep ERROR "$work/postgres.log";exit 1; }
psql -Xq -v ON_ERROR_STOP=1 -f deploy/web-remote/scripts/console-roles.sql
psql -Xq -v ON_ERROR_STOP=1 <<'SQL'
DO $$ BEGIN
ASSERT (SELECT count(*) FROM _sqlx_migrations WHERE success)=14;
ASSERT (SELECT count(*) FROM browsers WHERE scope='account' AND revoked_at IS NOT NULL)=1;
ASSERT (SELECT count(*) FROM browsers WHERE scope='account' AND revoked_at IS NULL)=1;
ASSERT (SELECT count(*) FROM bindings WHERE NOT rtc_v1 AND NOT browser_grant_v1)=1;
ASSERT (SELECT ever_trusted AND trust_public_key=decode(repeat('42',32),'hex') FROM accounts WHERE subject='trusted');
ASSERT (SELECT ever_trusted IS NULL FROM accounts WHERE subject='unknown');
ASSERT NOT EXISTS (SELECT FROM site.staff);
ASSERT NOT has_table_privilege('remote_console','accounts','SELECT');
ASSERT NOT has_table_privilege('remote_console','bindings','SELECT');
ASSERT NOT has_table_privilege('remote_console','browsers','SELECT');
ASSERT NOT has_table_privilege('remote_console','security_events','SELECT');
ASSERT NOT has_table_privilege('remote_directory','bindings','SELECT');
END $$;
SET ROLE remote_directory;
INSERT INTO site.members(issuer,subject,email,verified,registered,snapshot)
VALUES('fixture','trusted','member@example.test',true,now(),gen_random_uuid());
UPDATE site.settings SET synced=now();
RESET ROLE;
SET ROLE remote_console;
SELECT masked FROM site.directory;
RESET ROLE;
-- Mirror console-init and console-recover on a disposable synthetic staff realm.
INSERT INTO site.invites(email,role,kind) VALUES('owner@example.test','owner','init');
SET ROLE remote_directory;
UPDATE site.invites SET issuer='staff',subject='first',delivered=true WHERE kind='init';
SET ROLE remote_console;
DO $$ BEGIN
ASSERT site.activate('staff','first','owner@example.test',extract(epoch from now())::bigint);
ASSERT NOT site.activate('staff','first','owner@example.test',extract(epoch from now())::bigint);
END $$;
INSERT INTO site.sessions(digest,staff,version,auth_time,idle_until)
SELECT decode(repeat('45',32),'hex'),ref,version,extract(epoch from now())::bigint,now()+interval '5 minutes' FROM site.staff;
RESET ROLE;
INSERT INTO site.invites(email,role,kind) VALUES('new@example.test','owner','recover');
SET ROLE remote_directory;
UPDATE site.invites SET issuer='staff',subject='second',delivered=true WHERE kind='recover';
SET ROLE remote_console;
DO $$ BEGIN
ASSERT site.activate('staff','second','new@example.test',extract(epoch from now())::bigint);
ASSERT NOT site.activate('staff','second','new@example.test',extract(epoch from now())::bigint);
ASSERT (SELECT count(*) FROM site.staff WHERE enabled AND role='owner')=1;
ASSERT NOT EXISTS (SELECT FROM site.staff WHERE subject='first' AND enabled);
ASSERT NOT EXISTS (SELECT FROM site.sessions);
ASSERT (SELECT count(*) FROM site.audit WHERE result='activated')=2;
ASSERT NOT has_table_privilege('remote_console','site.staff','UPDATE');
ASSERT NOT has_table_privilege('remote_console','site.audit','DELETE');
END $$;
SQL
echo "Restored V3 and migrated as remote_app twice. Roles, roots, revoked browsers scope, staff onboarding and owner recovery verified."
