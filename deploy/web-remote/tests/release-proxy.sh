# Sourced only by the isolated stack. Uses the built service binaries,
# a one-use certificate, loopback ports and the disposable PostgreSQL socket.
start_release_proxy(){
  local base="deploy/web-remote"
  export ACCOUNT_LISTEN="127.0.0.1:$account_port" WEB_ORIGIN="$TEST_SITE"
  export OIDC_DESKTOP_ID=desktop OIDC_WEB_ID=web OIDC_WEB_SECRET="$TEST_CLIENT_SECRET"
  export DATABASE_URL="postgresql://account_test@localhost:5453/postgres?host=$work"
  export RELAY_SECRET
  RELAY_SECRET=$(openssl rand -hex 32)
  local pg=(-h "$work" -p 5453 -U account_test -d postgres -v ON_ERROR_STOP=1)
  local owner="$(cat "$TEST_CONSOLE")"
  [[ $owner =~ ^[a-f0-9-]{36}$ ]]
  psql -X "${pg[@]}" -q -c "INSERT INTO site.staff(issuer,subject,role) VALUES('$STAFF_ISSUER','$owner','owner');"
  CONSOLE_LISTEN="127.0.0.1:$console_port" CONSOLE_ORIGIN="$TEST_SITE" DATABASE_URL="postgresql://remote_console@localhost:5453/postgres?host=$work" target/release/web-account site-console >"$work/console.log" 2>&1 &
  children+=("$!")
  DIRECTORY_DATABASE_URL="postgresql://remote_directory@localhost:5453/postgres?host=$work" CLEANUP_CLIENT_SECRET="$cleanup_secret" target/release/web-account cleanup-identities >"$work/directory.log" 2>&1 &
  children+=("$!")
  target/release/web-account >"$work/account.log" 2>&1 &
  children+=("$!")
  WEB_RELAY_LOCAL_PROXY=1 WEB_RELAY_PORT="$relay_port" WEB_RELAY_ORIGIN="$WEB_ORIGIN" \
    target/release/web-relay >"$work/relay.log" 2>&1 &
  children+=("$!")
  for _ in {1..100};do
    if bash "$base/scripts/healthcheck.sh" 2>/dev/null;then break;fi
    sleep .1
  done
  bash "$base/scripts/healthcheck.sh" || { cat "$work/account.log";return 1; }
  WEB_RELAY_PORT="$relay_port" bash "$base/scripts/healthcheck.sh"
  curl -ksf --retry 5 --retry-connrefused --max-time 5 "$TEST_SITE/" -o /dev/null
  [[ "$(curl -ks -o /dev/null -w '%{http_code}' "$TEST_SITE/api/v1/me")" == 401 ]]
  [[ "$(curl -ks -o /dev/null -w '%{http_code}' "$TEST_SITE/internal/v1/relay")" == 404 ]]
  echo 'Release account, relay, Nginx and isolated PostgreSQL ready'
}

restore_account_backup(){
  local pg=(-h "$work" -p 5453 -U account_test)
  # Include a live test session so that a no-op freeze would fail the check.
  query "INSERT INTO web_sessions(id_digest,account_id,session_epoch,auth_time,idle_until,expires_at,remembered)
    SELECT decode(repeat('fa',32),'hex'),id,session_epoch,0,now()+interval '1 hour',now()+interval '1 hour',false
    FROM accounts WHERE issuer='$TEST_ISSUER' AND state='active'" >/dev/null
  pg_dump "${pg[@]}" -Fc -d postgres -f "$work/account.dump"
  createdb "${pg[@]}" restore_test
  pg_restore "${pg[@]}" --exit-on-error -d restore_test "$work/account.dump"
  restored(){ psql -X -v ON_ERROR_STOP=1 "${pg[@]}" -d restore_test -Atc "$1"; }
  [[ "$(restored "SELECT count(*) FROM web_sessions")" -gt 0 ]]
  DATABASE_URL="postgresql://account_test@localhost:5453/restore_test?host=$work" target/release/web-account freeze-restored
  [[ "$(restored "SELECT count(*) FROM accounts WHERE state='active'")" == 0 ]]
  for table in web_sessions challenges connections tickets; do
    [[ "$(restored "SELECT count(*) FROM $table")" == 0 ]]
  done
  [[ "$(query "SELECT state FROM accounts WHERE issuer='$TEST_ISSUER'")" == active ]]
  echo "PostgreSQL dump, isolated restore, session invalidation and freeze verified"
}

start_identity_proxy(){
  mkdir "$work/logs"
  openssl req -x509 -newkey rsa:2048 -nodes -days 1 -subj /CN=Fixture -keyout "$work/ca.key" -out "$work/ca.pem" 2>/dev/null
  openssl req -new -newkey rsa:2048 -nodes -subj /CN=127.0.0.1 \
    -keyout "$work/privkey.pem" -out "$work/site.csr" 2>/dev/null
  echo 'subjectAltName=IP:127.0.0.1,DNS:localhost' > "$work/san"
  openssl x509 -req -days 1 -in "$work/site.csr" -CA "$work/ca.pem" -CAkey "$work/ca.key" -CAcreateserial -extfile "$work/san" -out "$work/fullchain.pem" 2>/dev/null
  export ISOLATED_WEB_CA="$work/ca.pem"
  python3 -I -B deploy/web-remote/tests/identity_proxy.py "$work" "$site_port" "$account_port" "$relay_port" "$console_port" "$kc" "$origin_port"
  nginx -p "$work/" -c "$work/nginx.conf" -g "daemon off;" &
  children+=("$!")
  curl --cacert "$ISOLATED_WEB_CA" -fsS --retry 5 --retry-connrefused --max-time 8 "$TEST_ISSUER/.well-known/openid-configuration" -o /dev/null
}
