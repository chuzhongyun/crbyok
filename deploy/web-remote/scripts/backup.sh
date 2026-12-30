#!/usr/bin/env bash
# Run while new registration, binding and credential changes are suspended.
set -euo pipefail
umask 077
env_file=${1:?absolute path to rendered compose.env}
backup_root=${2:?absolute path on encrypted storage}
[[ $env_file == /* && $backup_root == /* && -d "$backup_root" ]]
cd "$(dirname "$0")/.."
out=$(mktemp -d "$backup_root/web-remote.XXXXXXXX")
compose=(docker compose --env-file "$env_file" -f docker-compose.yml)
for name in accounts-db identity-db;do
    "${compose[@]}" exec -T "$name" sh -ec 'exec pg_dump -U "$POSTGRES_USER" -d "$POSTGRES_DB" -Fc --no-owner --no-privileges' > "$out/$name.dump"
    "${compose[@]}" exec -T "$name" pg_restore --list < "$out/$name.dump" >/dev/null
done
(cd "$out" && shasum -a 256 ./*.dump > SHA256SUMS)
printf 'Verified archive lists and stored checksums in %s\n' "$out"
