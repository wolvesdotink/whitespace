#!/bin/bash
# Makes and keeps every secret of a hub, on the operator's offline machine.
# The folder it writes is the only copy outside the servers: keep it on an
# encrypted disk and a second one elsewhere.
#
#   keys.sh new <folder>              the root key, the seeds, the passwords
#   keys.sh certify <folder>          30-day certificates of the hub's keys
#   keys.sh pack <folder> <site.env>  hub/ and database/, each server's /etc/whitespace;
#                                     needs <folder>/backup.known_hosts and
#                                     the texts in <folder>/legal-texts
#
# Running `certify` and `pack` again is the renewal. WS_ROOTKEY names the
# tool; by default it is the release's.
set -euo pipefail
umask 077
command=${1:-} dir=${2:?folder}
rootkey=${WS_ROOTKEY:-$(realpath "$(dirname "$0")")/../bin/ws-rootkey}
secret() { cat "$dir/secrets/$1"; }

case $command in
new)
  mkdir "$dir" "$dir/secrets" "$dir/certificates"
  "$rootkey" generate "$dir/root"
  for name in media.seed directory.seed grant.seed provider.seed franking.key database.password files.password wal.password; do
    openssl rand -hex 32 >"$dir/secrets/$name"
  done
  for role in media directory grant provider; do
    "$rootkey" public-key "$dir/secrets/$role.seed" "$dir/$role.public" | tee "$dir/$role.txt"
  done
  for server in hub database; do
    ssh-keygen -q -t ed25519 -N '' -C "whitespace-$server-backup" -f "$dir/secrets/$server.ssh"
  done
  ;;
certify)
  now=$(date +%s)
  mkdir "$dir/certificates/$now"
  for role in media directory grant; do
    "$rootkey" certify "$dir/root/root.secret" "$dir/$role.public" "$dir/certificates/$now/$role.cert" \
      --role "$role" --issued-at "$now" --valid-until $((now + 30 * 86400))
  done
  ;;
pack)
  site=$(realpath "${3:?site.env}")
  # shellcheck source=site.example.env
  . "$site"
  newest=$(find "$dir/certificates" -mindepth 1 -maxdepth 1 | sort -V | tail -1)
  rm -rf "$dir/hub" "$dir/database"
  mkdir "$dir/hub" "$dir/database"
  for server in hub database; do
    cp "$site" "$dir/$server/site.env"
    cp "$dir/secrets/$server.ssh" "$dir/$server/backup.key"
    cp "$dir/secrets/$server.ssh.pub" "$dir/$server/backup.key.pub"
    cp "$dir/backup.known_hosts" "$dir/$server/"
  done
  cp -r "$newest" "$dir/hub/certificates"
  cp -r "$dir/legal-texts" "$dir/hub/"
  database_url="DATABASE_URL=postgres://whitespace:$(secret database.password)@$DATABASE_IP/whitespace"
  provider_id=$(sed -n 's/^working key //p' "$dir/provider.txt")
  cat >"$dir/hub/api.env" <<EOF
$database_url
WS_HUB_ROOT_KEY_FILE=/opt/whitespace/current/root.public
WS_HUB_KEY_CERTIFICATES=/etc/whitespace/certificates
WS_DIRECTORY_PROVIDERS_FILE=/etc/whitespace/providers.json
WS_HUB_MEDIA_KEY_SEED=$(secret media.seed)
WS_HUB_DIRECTORY_KEY_SEED=$(secret directory.seed)
WS_HUB_GRANT_KEY_SEED=$(secret grant.seed)
WS_HUB_FRANKING_KEY=$(secret franking.key)
WS_API_TRUSTED_PROXY_HOPS=1
WS_API_LEGAL_TEXTS_DIR=/etc/whitespace/legal-texts
WS_STORAGE_DIR=/srv/whitespace/files
WS_STORAGE_PROVIDER_ID=$provider_id
WS_STORAGE_BASE_URL=https://$HUB_HOST/hosted-storage
$(grep '^WS_' "$site" || true)
EOF
  printf '{"providers": [{"identity_key": "%s", "addresses": ["https://%s/hosted-storage"]}]}\n' \
    "$(basenc --base64url -w0 "$dir/provider.public" | tr -d =)" "$HUB_HOST" >"$dir/hub/providers.json"
  echo "$database_url" >"$dir/hub/worker.env"
  secret files.password >"$dir/hub/restic.password"
  secret database.password >"$dir/database/database.password"
  cat >"$dir/database/pgbackrest.conf" <<EOF
[global]
repo1-type=sftp
repo1-path=$BACKUP_PATH/database
repo1-sftp-host=$BACKUP_HOST
repo1-sftp-host-port=$BACKUP_PORT
repo1-sftp-host-user=$BACKUP_USER
repo1-sftp-host-key-hash-type=sha256
repo1-sftp-host-key-check-type=strict
repo1-sftp-known-host=/etc/pgbackrest/backup.known_hosts
repo1-sftp-private-key-file=/etc/pgbackrest/backup.key
repo1-sftp-public-key-file=/etc/pgbackrest/backup.key.pub
repo1-cipher-type=aes-256-cbc
repo1-cipher-pass=$(secret wal.password)
# One full backup a day: 14 of them, and the log from the oldest on.
repo1-retention-full=14
repo1-bundle=y
compress-type=zst
start-fast=y
log-level-console=warn
log-level-file=off

[whitespace]
pg1-path=/srv/whitespace/postgres
EOF
  ;;
*)
  echo "usage: keys.sh new|certify <folder> | keys.sh pack <folder> <site.env>" >&2
  exit 2
  ;;
esac
