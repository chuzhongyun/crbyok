#!/usr/bin/env bash
# Isolated real OIDC, SMTP and loopback callbacks. No live realm or SMTP settings.
set -euo pipefail
cd "$(dirname "$0")/../../.."
umask 077
work=$(mktemp -d)
unset ACCOUNT_TEST_SOCKET TEST_SITE WEB_RELAY_PORT
export TEST_TOPOLOGY="${TEST_TOPOLOGY:-single-tls}"
case "$TEST_TOPOLOGY" in
  single-tls|single-cdn) web_host=127.0.0.1 ;;
  dual-tls|dual-cdn) web_host=localhost ;;
  *) echo "Unsupported test topology" >&2; exit 1 ;;
esac
suite=${1:-}
export CRBYOK_DATA_DIR="$work/data"
export NO_PROXY=127.0.0.1,localhost no_proxy=127.0.0.1,localhost
children=()
cleanup(){
  for pid in "${children[@]:-}";do if [[ -n "$pid" ]];then kill "$pid" 2>/dev/null || true;fi;done
  # Playwright can wait for the other test process after a failed assertion.
  # Only escalate for remaining children of this isolated test shell.
  for _ in {1..40}; do
    [[ -z "$(jobs -pr)" ]] && break
    sleep .25
  done
  for pid in $(jobs -pr); do kill -KILL "$pid" 2>/dev/null || true; done
  wait || true
  if [[ -f "$work/pg/postmaster.pid" ]]; then pg_ctl -w -D "$work/pg" stop; fi
  rm -rf "$work"
}
trap cleanup EXIT
trap 'exit 1' INT TERM
fetch(){
  local path="$work/$1"
  if [[ -n "${ACCOUNT_TEST_ARCHIVES:-}" && -f "$ACCOUNT_TEST_ARCHIVES/$1" ]];then
    cp "$ACCOUNT_TEST_ARCHIVES/$1" "$path"
  else
    curl --retry 2 --max-time 240 -fsSL "$2" -o "$path"
  fi
  printf '%s  %s\n' "$3" "$path" |shasum -a 256 -c -
  tar xzf "$path" -C "$work"
}
identity(){
  npm --prefix apps/web-remote run build:crypto
  cargo run --locked --quiet -p remote-web-crypto --example device_vector | node deploy/web-remote/tests/device.mjs
  cargo build --locked --features web-account/isolated-test-ca -p web-account --example identity --bin web-account
  local platform digest
  case "$(uname -s)-$(uname -m)" in
    Darwin-x86_64) platform=darwin-amd64;digest=53ef44158d9219f17f6373f7f5abee0febe65f1affecff3808b2390e7932484b;;
    Darwin-arm64) platform=darwin-arm64;digest=b4a10f859ceaef30f19aa320571a4ea0c885d127e67dcede2bb4da66dd15443a;;
    Linux-x86_64) platform=linux-amd64;digest=f4c0d62fcb32faa9747037990dc7667a255224055c9ed482511448fd85e94e20;;
    Linux-aarch64) platform=linux-arm64;digest=50d1fbf5d9bb63c0eb283ec6061ae3bbe22ad37ec18115687303355514730874;;
    *) echo 'Unsupported test platform' >&2;return 1;;
  esac
  fetch kc.tgz https://github.com/keycloak/keycloak/releases/download/26.8.3/keycloak-26.8.3.tar.gz 93c1f35fe34d210332c54f16ce7feb6e01b4da456baa5d6700d18125b98e2641
  cp -R deploy/web-remote/theme/crbyok "$work/keycloak-26.8.3/themes/"
  fetch mp.tgz "https://github.com/axllent/mailpit/releases/download/v1.35.1/mailpit-$platform.tar.gz" "$digest"
  read -r kc mp SMTP_PORT web desktop site_port account_port relay_port console_port origin_port < <(python3 - <<'PY'
import socket
sockets=[socket.socket() for _ in range(10)]
for s in sockets: s.bind(('127.0.0.1',0))
print(*(s.getsockname()[1] for s in sockets))
PY
)
  export KC_BASE="http://127.0.0.1:$kc" MP_BASE="http://127.0.0.1:$mp" SMTP_PORT
  export WEB_CALLBACK="http://127.0.0.1:$web/callback" DESKTOP_CALLBACK="http://127.0.0.1:$desktop/callback"
  export KC_BOOTSTRAP_ADMIN_USERNAME=fixture
  KC_BOOTSTRAP_ADMIN_PASSWORD=$(openssl rand -hex 32)
  TEST_REALM="test$(openssl rand -hex 6)"
  if [[ "$suite" == all ]];then TEST_REALM=crbyok; export KC_HOSTNAME="https://127.0.0.1:$site_port"; fi
  TEST_CLIENT_SECRET=$(openssl rand -hex 32)
  export KC_BOOTSTRAP_ADMIN_PASSWORD TEST_REALM TEST_CLIENT_SECRET TEST_ISSUER="$KC_BASE/realms/$TEST_REALM"
  "$work/mailpit" -l "127.0.0.1:$mp" -s "127.0.0.1:$SMTP_PORT" >"$work/mail.log" 2>&1 &
  children+=("$!")
  local mail_pid=$!
  for _ in {1..100}; do
    kill -0 "$mail_pid" 2>/dev/null || { echo 'Mailpit stopped before startup' >&2; return 1; }
    if curl -fs --max-time 2 "$MP_BASE/api/v1/messages" >/dev/null; then break; fi
    sleep .1
  done
  curl -fs --max-time 2 "$MP_BASE/api/v1/messages" >/dev/null
  JAVA_OPTS_KC_HEAP="-Xms128m -Xmx512m" "$work/keycloak-26.8.3/bin/kc.sh" start-dev --proxy-headers=xforwarded --features=update-email --http-host=127.0.0.1 --http-port="$kc" --cache=local >"$work/kc.log" 2>&1 &
  children+=("$!")
  for _ in {1..150};do
    kill -0 "${children[1]}" || { tail -10 "$work/kc.log";return 1; }
    if curl -fs --max-time 2 "$KC_BASE/realms/master" >/dev/null;then break;fi
    sleep 1
  done
  export EVENT_CURSOR="$work/checkpoint" ACCOUNT_LISTEN="127.0.0.1:$web"
  export OIDC_ISSUER="$TEST_ISSUER" KEYCLOAK_PRIVATE_ORIGIN="$KC_BASE"
  EVENT_CLIENT_SECRET=$(openssl rand -hex 32)
  export EVENT_CLIENT_SECRET
  python3 -c 'import time;print(int(time.time()*1000)-7*86400000)' > "$EVENT_CURSOR"
  if [[ "$suite" == all ]]; then
    local cleanup_secret
    cleanup_secret=$(openssl rand -hex 32)
    export TEST_SITE="https://$web_host:$site_port"
    export TEST_ISSUER="$KC_HOSTNAME/realms/$TEST_REALM" OIDC_ISSUER="$KC_HOSTNAME/realms/$TEST_REALM"
    export TEST_CONSOLE="$work/owner" STAFF_ISSUER="$KC_HOSTNAME/realms/crbyok-staff"
    CONSOLE_SECRET=$(openssl rand -hex 32)
    STAFF_INVITE_SECRET=$(openssl rand -hex 32)
    export STAFF_INVITE_SECRET
    STAFF_EVENT_SECRET=$(openssl rand -hex 32)
    DIRECTORY_CLIENT_SECRET=$(openssl rand -hex 32)
    TEST_STAFF_PASSWORD="Aa2!$(openssl rand -hex 20)"
    export CONSOLE_SECRET STAFF_EVENT_SECRET DIRECTORY_CLIENT_SECRET TEST_STAFF_PASSWORD
    cargo build --locked --release --features web-account/isolated-test-ca -p web-account -p web-relay
  fi
  CLEANUP_CLIENT_SECRET="${cleanup_secret:-}" python3 deploy/web-remote/tests/realm.py create
  if [[ "$suite" == all ]];then
    . deploy/web-remote/tests/release-proxy.sh
    start_identity_proxy
  fi
  target/debug/examples/identity >"$work/fixture.log" 2>&1 &
  children+=("$!")
  for _ in {1..300};do
    grep -q ready "$work/fixture.log" && break
    kill -0 "$!" 2>/dev/null || break
    sleep .1
  done
  if ! grep -q ready "$work/fixture.log"; then
    echo 'The isolated identity fixture did not become ready' >&2
    grep -E 'panicked at|^Error:' "$work/fixture.log" | cut -d '?' -f1 | head -3 >&2 || true
    return 1
  fi
  if [[ "$suite" == all ]]; then
    start_release_proxy
  fi
  if [[ "$suite" == all ]];then
    export TEST_BEFORE_RESET="$work/before-reset"
    query(){ psql -X -v ON_ERROR_STOP=1 -h "$work" -p 5453 -U account_test -d postgres -Atc "$1"; }
    node deploy/web-remote/tests/auth-concurrency.mjs
    node deploy/web-remote/tests/identity.mjs &
    local browser=$!
    children+=("$browser")
    for _ in {1..450}; do
      if [[ -f "$TEST_BEFORE_RESET" ]]; then break; fi
      kill -0 "$browser" 2>/dev/null || { cat "$work/console.log" "$work/directory.log"; return 1; }
      sleep 1
    done
    [[ -f "$TEST_BEFORE_RESET" ]]
    restore_account_backup
    touch "$TEST_BEFORE_RESET.done"
    wait "$browser"
  else
    node deploy/web-remote/tests/identity.mjs || { cat "$work/fixture.log";return 1; }
  fi
  grep -q matched "$work/fixture.log"
  python3 deploy/web-remote/tests/realm.py verify
  if [[ -n "${ACCOUNT_TEST_SOCKET:-}" ]];then
    query(){ psql -X -v ON_ERROR_STOP=1 -h "$work" -p 5453 -U account_test -d postgres -Atc "$1"; }
    sync_events(){
      if [[ "$suite" == all ]]; then
        local last="$(cat "$EVENT_CURSOR")"
        for _ in {1..100}; do
          if [[ $(cat "$EVENT_CURSOR") -gt "$last" ]]; then return 0; fi
          sleep .1
        done
        cat "$work/account.log"
        return 1
      else
        DATABASE_URL="postgresql://account_test@localhost:5453/postgres?host=$work" target/debug/web-account sync-identity-once
      fi
    }
    sync_events
    sync_events
    [[ "$(query "SELECT state FROM accounts WHERE issuer='$TEST_ISSUER'")" == frozen ]]
    local before
    before=$(query "SELECT session_epoch FROM accounts WHERE issuer='$TEST_ISSUER'")
    sync_events
    [[ "$(query "SELECT session_epoch FROM accounts WHERE issuer='$TEST_ISSUER'")" == "$before" ]]
    for action in remove-test-otp disable; do
      sleep 1
      python3 deploy/web-remote/tests/realm.py "$action"
      sync_events
      sync_events
      local after
      after=$(query "SELECT session_epoch FROM accounts WHERE issuer='$TEST_ISSUER'")
      [[ "$after" -gt "$before" ]]
      before="$after"
    done
    echo "Rust event catch-up, replay, password reset, MFA removal and administrative disable verified"
    if [[ "$suite" == all ]]; then
      # The store tests cover the user-authorized transition. Here start with
      # one committed tombstone after the MFA and disable cases in this realm.
      query "UPDATE accounts SET state='deleted' WHERE issuer='$TEST_ISSUER' AND state='frozen'" >/dev/null
      CLEANUP_CLIENT_SECRET="$cleanup_secret" target/release/web-account cleanup-identities --once
      python3 deploy/web-remote/tests/realm.py deleted
      [[ "$(query "SELECT count(*) FROM accounts WHERE issuer='$TEST_ISSUER' AND identity_removed_at IS NOT NULL")" == 1 ]]
      query "UPDATE accounts SET identity_removed_at=NULL WHERE issuer='$TEST_ISSUER'" >/dev/null
      CLEANUP_CLIENT_SECRET="$cleanup_secret" target/release/web-account cleanup-identities --once
      [[ "$(query "SELECT count(*) FROM accounts WHERE issuer='$TEST_ISSUER' AND identity_removed_at IS NOT NULL")" == 1 ]]
      echo "Isolated provider deletion and lost acknowledgement retry verified"
    fi
  fi
}
account(){
  export ACCOUNT_TEST_SOCKET="$work"
  initdb -D "$work/pg" -U account_test --no-locale --encoding UTF8 --auth-local=trust --auth-host=reject >/dev/null
  pg_ctl -D "$work/pg" -l "$work/postgres.log" -o "-c listen_addresses='' -k $work -p 5453" -w start
  cargo test --locked -p web-account
}
case ${1:-} in
  account|all) account; identity;;
  transport|failures) account;;
  identity) identity;;
  *) echo "Unknown account test suite" >&2;exit 2;;
esac
