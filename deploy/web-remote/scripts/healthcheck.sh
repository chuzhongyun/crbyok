#!/usr/bin/env bash
set -euo pipefail
path=/health
if [[ -n "${WEB_RELAY_PORT:-}" ]];then
    port="$WEB_RELAY_PORT"
elif [[ -n "${CONSOLE_LISTEN:-}" ]]; then
    port=${CONSOLE_LISTEN##*:}
    path=/ready
else
    port=${ACCOUNT_LISTEN##*:}
    path=/ready
fi
[[ $port =~ ^[0-9]{1,5}$ && $port -gt 0 && $port -lt 65536 ]]
exec 3<>"/dev/tcp/127.0.0.1/$port"
printf 'GET %s HTTP/1.0\r\nHost: localhost\r\nConnection: close\r\n\r\n' "$path" >&3
IFS= read -rt 2 status <&3
[[ $status == HTTP/*" 200 "* ]]
while IFS= read -rt 2 header <&3; do
    [[ $header != $'\r' ]] || break
done
IFS= read -rt 2 -n 2 body <&3
[[ $body == ok ]]
