#!/bin/bash
# Makes and keeps every secret of a hub, on the operator's offline machine.
# The folder it writes is the only copy outside the servers: keep it on an
# encrypted disk and a second one elsewhere.
#
#   keys.sh new <folder>              the root key, the seeds, the passwords
#   keys.sh web-push <folder>         the key of web push alone, for a folder
#   keys.sh email <folder>            that an earlier `new` made without it, or
#                                     the key of the email addresses
#   keys.sh certify <folder>          30-day certificates of the hub's keys
#   keys.sh pack <folder> <site.env>  hub/, database/ and transcoder/, each
#                                     server's /etc/whitespace, the last one
#                                     without a secret;
#                                     needs <folder>/backup.known_hosts and
#                                     the texts in <folder>/legal-texts, and
#                                     takes apple.p8, google.json,
#                                     reviewer.token, shield.password,
#                                     orders.password, mail.password,
#                                     hetzner.token and franking.retired, a
#                                     key on each line, from <folder>/secrets
#
# Running `certify` and `pack` again is the renewal. WS_ROOTKEY names the
# tool; by default it is the release's.
set -euo pipefail
umask 077
command=${1:-} dir=${2:?folder}
rootkey=${WS_ROOTKEY:-$(realpath "$(dirname "$0")")/../bin/ws-rootkey}
secret() { cat "$dir/secrets/$1"; }
has() { [ -s "$dir/secrets/$1" ]; }
stop() { echo "keys.sh: $*" >&2; exit 1; }

case $command in
new)
  mkdir "$dir" "$dir/secrets" "$dir/certificates"
  "$rootkey" generate "$dir/root"
  for name in media.seed directory.seed grant.seed provider.seed franking.key database.password files.password wal.password web-push.key email.key; do
    openssl rand -hex 32 >"$dir/secrets/$name"
  done
  for role in media directory grant provider; do
    "$rootkey" public-key "$dir/secrets/$role.seed" "$dir/$role.public" | tee "$dir/$role.txt"
  done
  for server in hub database; do
    ssh-keygen -q -t ed25519 -N '' -C "whitespace-$server-backup" -f "$dir/secrets/$server.ssh"
  done
  ;;
web-push | email)
  # Another key would end the push of every browser, or lose every address.
  ! has "$command.key" || stop "there is one already"
  openssl rand -hex 32 >"$dir/secrets/$command.key"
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
  # Only what the file sets, however it writes it.
  unset DATABASE_URL WAKE_URLS "${!WS_@}" "${!ORDERS_@}"
  # shellcheck source=site.example.env
  . "$site"
  for name in ${DATABASE_URL+DATABASE_URL} "${!WS_@}" "${!ORDERS_@}"; do
    case $name in
    # Both servers get the site file.
    DATABASE_URL | WS_HUB_*_SEED | WS_HUB_*FRANKING_KEY* | WS_HUB_EMAIL_KEY | WS_WEB_PUSH_KEY | WS_APPLE_PUSH_KEY | WS_GOOGLE_PUSH_SERVICE_ACCOUNT | WS_REVIEWER_TOKEN | WS_STRIPE_KEY | WS_STRIPE_WEBHOOK_SECRETS | WS_SHIELD_PASSWORD | WS_MAIL_PASSWORD | ORDERS_PASSWORD | WS_OPS_HETZNER_TOKEN*)
      stop "$name is a secret and does not belong in the site file: see docs/deploy.md" ;;
    esac
  done
  # The settings that match $1, without the empty ones, which count as unset.
  settings() {
    local name
    for name in "${!WS_@}"; do [[ ! $name =~ $1 || -z ${!name} ]] || echo "$name=${!name}"; done
  }
  # What is not there is off, and the operator reads so at every renewal. A
  # part of a setting would keep the hub from starting, so it stops here.
  push=
  if ! has web-push.key; then
    echo "off: pushes to browsers and through distributors. This makes their key: keys.sh web-push $dir"
  elif [ -z "${WS_WEB_PUSH_CONTACT:-}" ]; then
    echo "off: pushes to browsers and through distributors. The site file has no WS_WEB_PUSH_CONTACT"
  else
    push="WS_WEB_PUSH_KEY=$(secret web-push.key)"$'\n'"WS_WEB_PUSH_CONTACT=$WS_WEB_PUSH_CONTACT"
  fi
  if has apple.p8; then
    : "${WS_APPLE_PUSH_KEY_ID:?is not in the site file}" "${WS_APPLE_PUSH_TEAM_ID:?is not in the site file}" \
      "${WS_APPLE_PUSH_TOPIC:?is not in the site file}"
    push+=$'\n'"WS_APPLE_PUSH_KEY=$(base64 -w0 "$dir/secrets/apple.p8")"
  elif [ -n "$(settings ^WS_APPLE_PUSH_)" ]; then
    stop "the site file has WS_APPLE_PUSH settings, and $dir/secrets/apple.p8 is missing or empty"
  else
    echo "off: pushes to iPhones. $dir/secrets/apple.p8 is missing or empty"
  fi
  if has google.json; then
    push+=$'\n'"WS_GOOGLE_PUSH_SERVICE_ACCOUNT=$(base64 -w0 "$dir/secrets/google.json")"
  else
    echo "off: pushes to Android phones through Google. $dir/secrets/google.json is missing or empty"
  fi
  pay=
  if has stripe.key; then
    has stripe.webhooks || stop "$dir/secrets/stripe.webhooks is missing or empty, and payments need it"
    pay="WS_STRIPE_KEY=$(secret stripe.key)"$'\n'"WS_STRIPE_WEBHOOK_SECRETS=$(grep . "$dir/secrets/stripe.webhooks" | paste -sd,)"
    pay+=$'\n'"WS_PAYMENTS_APP_URL=https://$APP_HOST"
  elif [ "${WS_STRIPE_LIVE:-off}" != off ]; then
    stop "the site file has WS_STRIPE_LIVE, and $dir/secrets/stripe.key is missing or empty"
  else
    echo "off: payments. $dir/secrets/stripe.key is missing or empty"
  fi
  # The hub and the worker refuse the same, but only on the server.
  if [ "${WS_OPEN_PAID_WORK:-off}" = on ]; then
    [ "${WS_OPEN_VOICES:-off}${WS_OPEN_PROJECTS:-off}" = onon ] || stop "WS_OPEN_PAID_WORK=on in the site file needs WS_OPEN_VOICES=on and WS_OPEN_PROJECTS=on too"
    [ -n "$pay" ] || stop "the site file has WS_OPEN_PAID_WORK=on, and $dir/secrets/stripe.key is missing or empty"
  fi
  reviewer=
  if [ -n "${WS_REVIEWER_URL:-}" ]; then
    : "${WS_REVIEWER_MODEL:?is not in the site file}"
    reviewer="$(settings ^WS_REVIEWER_)"$'\n'"WS_REVIEWER_TOKEN=$(! has reviewer.token || secret reviewer.token)"
  else
    echo "off: the comment reviewer. Comments wait until the site file has WS_REVIEWER_URL"
  fi
  shield=
  if has shield.password; then
    : "${WS_SHIELD_USER:?is not in the site file}"
    # In quotes, as systemd reads it: a password can hold any character.
    shield="WS_SHIELD_PASSWORD=\"$(secret shield.password | sed 's/[\\"]/\\&/g')\""
  elif [ -n "${WS_SHIELD_USER:-}" ]; then
    stop "the site file has WS_SHIELD_USER, and $dir/secrets/shield.password is missing or empty"
  else
    echo "off: the list of known pictures of child abuse. $dir/secrets/shield.password is missing or empty"
  fi
  # The hub takes addresses only where it can write to them.
  mail=
  email=
  if has mail.password; then
    : "${WS_MAIL_HOST:?is not in the site file}" "${WS_MAIL_USER:?is not in the site file}" \
      "${WS_MAIL_FROM:?is not in the site file}"
    # Never a new one here: it would lose the addresses under the one before.
    has email.key || stop "$dir/secrets/email.key is missing or empty. If the hub had one, bring it back. If not, make it with keys.sh email"
    email="WS_HUB_EMAIL_KEY=$(secret email.key)"
    mail="$(settings ^WS_MAIL_)"$'\n'"WS_MAIL_APP_URL=https://$APP_HOST"$'\n'"WS_MAIL_PASSWORD=\"$(secret mail.password | sed 's/[\\"]/\\&/g')\""
  elif [ -n "$(settings ^WS_MAIL_)" ]; then
    stop "the site file has WS_MAIL settings, and $dir/secrets/mail.password is missing or empty"
  else
    echo "off: emails of the hub. $dir/secrets/mail.password is missing or empty"
  fi
  # A file for curl, so that the password is in no list of processes. Empty, it
  # switches off what an earlier one switched on.
  orders=
  if has orders.password; then
    : "${ORDERS_USER:?is not in the site file}" "${WAKE_URLS:?is not in the site file}"
    [[ ${ORDERS_MAILBOX:-} =~ ^imaps://[^/@]+/[^/] ]] || stop "ORDERS_MAILBOX in the site file is missing or is not like imaps://mail.example.org/INBOX"
    orders="user = \"$(printf '%s:%s' "$ORDERS_USER" "$(secret orders.password)" | sed 's/[\\"]/\\&/g')\""
  elif [ -n "${ORDERS_MAILBOX:-}${ORDERS_USER:-}${WAKE_URLS:-}" ]; then
    stop "the site file has settings of the mailbox for authorities, and $dir/secrets/orders.password is missing or empty"
  else
    echo "off: the calls when an authority writes. An order at night waits until somebody reads the mail"
  fi
  if has hetzner.token; then
    : "${OPS_HOST:?is not in the site file}"
    has ops.password || openssl rand -hex 32 >"$dir/secrets/ops.password"
  elif [ -n "${OPS_HOST:-}" ]; then
    stop "the site file has OPS_HOST, and $dir/secrets/hetzner.token is missing or empty"
  else
    echo "off: the servers in the admin app. $dir/secrets/hetzner.token is missing or empty"
  fi
  newest=$(find "$dir/certificates" -mindepth 1 -maxdepth 1 | sort -V | tail -1)
  [ -n "${WS_TRANSCODER_URLS:-}" ] || echo "off: smaller versions of videos. The site file has no WS_TRANSCODER_URLS"
  rm -rf "$dir/hub" "$dir/database" "$dir/transcoder"
  mkdir "$dir/hub" "$dir/database" "$dir/transcoder"
  cp "$site" "$dir/transcoder/site.env"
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
WS_HUB_RETIRED_FRANKING_KEYS=$(! has franking.retired || grep . "$dir/secrets/franking.retired" | paste -sd,)
$(settings ^WS_ | grep -vE '^WS_(MAIL|OPS|REVIEWER|WEB_PUSH)_' || true)
$push
$pay
$shield
$email
EOF
  printf '{"providers": [{"identity_key": "%s", "addresses": ["https://%s/hosted-storage"]}]}\n' \
    "$(basenc --base64url -w0 "$dir/provider.public" | tr -d =)" "$HUB_HOST" >"$dir/hub/providers.json"
  cat >"$dir/hub/worker.env" <<EOF
$database_url
WS_API_LEGAL_TEXTS_DIR=/etc/whitespace/legal-texts
$(settings '^WS_(APPLE_PUSH|DATABASE|LOG|OPEN|PAYMENTS|REPORTER|STRIPE)_')
$reviewer
$mail
$email
$push
$pay
EOF
  # Empty, these switch off what an earlier folder switched on.
  : >"$dir/hub/hetzner.token"
  : >"$dir/database/ops.password"
  if has hetzner.token; then
    secret hetzner.token >"$dir/hub/hetzner.token"
    secret ops.password >"$dir/database/ops.password"
    cat >"$dir/hub/ops.env" <<EOF
DATABASE_URL=postgres://ws_ops:$(secret ops.password)@$DATABASE_IP/whitespace
WS_HUB_ROOT_KEY_FILE=/opt/whitespace/current/root.public
WS_OPS_ADMIN_ORIGIN=https://$ADMIN_HOST
$(settings '^WS_(LOG|OPS)_')
EOF
  fi
  secret files.password >"$dir/hub/restic.password"
  secret database.password >"$dir/database/database.password"
  printf '%s' "$orders" >"$dir/database/orders.curl"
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
  echo "usage: keys.sh new|web-push|email|certify <folder> | keys.sh pack <folder> <site.env>" >&2
  exit 2
  ;;
esac
