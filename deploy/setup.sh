#!/bin/bash
# Makes this Ubuntu 26.04 server a part of the platform, and installs or
# updates the release it lies in. Run as root from the unpacked release,
# after the server's folder of `keys.sh pack` lies at /etc/whitespace:
#
#   setup.sh database            Postgres on the volume, its backups
#   setup.sh hub worker          ws-api behind Caddy, and ws-worker beside it;
#                                ws-ops too, if there is a token for it
#   setup.sh worker              ws-worker on a server of its own
#   setup.sh transcoder          ws-transcode, always on a server of its own
#
# Running it again converges: that is how a setting, a renewed certificate or
# a new release takes effect. RESTORE=1 with `database` or `hub` fills a new,
# empty server from the backups before anything starts.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
release=$(dirname "$here")
# shellcheck source=site.example.env
. /etc/whitespace/site.env
export DEBIAN_FRONTEND=noninteractive
[ $# -gt 0 ] || { sed -n '2,17p' "$0" >&2; exit 2; }
has() { [[ " $roles " == *" $1 "* ]]; }
roles=$*
if has transcoder && [ $# -gt 1 ]; then
  echo "setup.sh: a transcoder needs a server of its own: it reads strangers' videos and is cut off from the others" >&2
  exit 1
fi

# Stops unless the setting $1 matches $2, which $3 says in words.
whole() {
  [[ ${!1:-} =~ ^($2)$ ]] && return
  echo "setup.sh: $1 in site.env is missing or is not $3, see \"Links that open the app\" in docs/app-stores.md" >&2
  exit 1
}
# The phone apps that open links. An operator without one sets nothing.
apple=${WS_APPLE_PUSH_TEAM_ID:-}${WS_APPLE_PUSH_TOPIC:-} android=${ANDROID_PACKAGE:-}${ANDROID_CERTS:-}
if [ -n "$apple" ]; then
  whole WS_APPLE_PUSH_TEAM_ID '[A-Z0-9]{10}' "Apple's team id of 10 characters"
  whole WS_APPLE_PUSH_TOPIC '[A-Za-z0-9-]+(\.[A-Za-z0-9-]+)+' "the iPhone app's bundle id"
fi
if [ -n "$android" ]; then
  print='([0-9A-F]{2}:){31}[0-9A-F]{2}'
  whole ANDROID_PACKAGE '[A-Za-z]\w*(\.[A-Za-z]\w*)+' "the Android app's package name"
  whole ANDROID_CERTS "$print(,$print)*" "SHA-256 fingerprints like AB:CD:..., with commas between them"
fi

# Browsers let a page ask for the passkeys of each host that its own lies below.
for host in "$HUB_HOST" "$ADMIN_HOST" "${OPS_HOST:-}"; do
  [[ $host != *."$APP_HOST" ]] || { echo "setup.sh: $host lies below APP_HOST, and its pages could ask for the passkeys of $APP_HOST: give it a name of its own" >&2; exit 1; }
done

(cd "$release" && sha256sum --quiet --check SHA256SUMS)
if has hub && ! grep -rqF "\"https://$APP_HOST\"" "$release/app/_expo"; then
  echo "setup.sh: the web app in this release was not built for https://$APP_HOST: pack it with this address, see \"Pack the release\" in docs/deploy.md" >&2
  exit 1
fi
chown -R root:root /etc/whitespace
find /etc/whitespace -type f -exec chmod 600 {} +
# The path to the public files is open; the secrets are root's, and systemd
# hands each service its own.
chmod 711 /etc/whitespace
for open in /etc/whitespace/{certificates,providers.json,legal-texts}; do
  [ ! -e "$open" ] || chmod -R a+rX "$open"
done

# --- Packages: Ubuntu's, and two projects' own repositories -----------------
packages=(nftables unattended-upgrades curl jq openssl ca-certificates)
# Each repository and package once: a renewed certificate or the way back must
# not wait for somebody's server.
if has database; then
  if [ ! -f /etc/apt/sources.list.d/pgdg.sources ]; then
    apt-get update -q
    apt-get install -qy postgresql-common
    mkdir -p /etc/postgresql-common/createcluster.d
    echo "create_main_cluster = false" >/etc/postgresql-common/createcluster.d/whitespace.conf
    /usr/share/postgresql-common/pgdg/apt.postgresql.org.sh -y
  fi
  packages+=(postgresql-19 pgbackrest)
fi
if has hub; then
  if [ ! -f /etc/apt/keyrings/caddy.gpg ]; then
    apt-get update -q
    apt-get install -qy curl gpg
    curl --proto '=https' -sSfL https://dl.cloudsmith.io/public/caddy/stable/gpg.key -o /tmp/caddy.asc
    echo "783dfee04b19e851a928cd87b34710213ebbe7628f98d9f34595ab83be578c00  /tmp/caddy.asc" | sha256sum --check --quiet
    gpg --dearmor --yes -o /etc/apt/keyrings/caddy.gpg /tmp/caddy.asc
    rm /tmp/caddy.asc
  fi
  echo "deb [signed-by=/etc/apt/keyrings/caddy.gpg] https://dl.cloudsmith.io/public/caddy/stable/deb/debian any-version main" \
    >/etc/apt/sources.list.d/caddy.list
  packages+=(caddy restic openssh-client aom-tools)
fi
# What is there stays as it is: unattended-upgrades updates it.
installed=$(dpkg-query -W -f '${db:Status-Abbrev}\n' "${packages[@]}" 2>/dev/null | grep -c '^ii' || true)
if [ "$installed" != ${#packages[@]} ]; then
  apt-get update -q
  apt-get install -qy --no-upgrade "${packages[@]}"
  # A newer C library has systemd start itself anew just after apt has ended,
  # and until that is done systemd answers nobody.
  sleep 2
  timeout 60 sh -c 'until systemctl daemon-reload 2>/dev/null; do sleep 1; done'
fi
cat >/etc/apt/apt.conf.d/52whitespace <<'EOF'
Unattended-Upgrade::Origins-Pattern { "site=apt.postgresql.org"; "site=dl.cloudsmith.io"; };
EOF

# --- Firewall ---------------------------------------------------------------
# The provider's firewall does not see the private network; this one does.
# SSH: the provider's firewall says from where.
open="tcp dport 22 accept"
! has hub || open+=$'\n    tcp dport 443 accept'
! has database || open+=$'\n    ip saddr { '"$APP_IPS"$' } ip daddr '"$DATABASE_IP"$' tcp dport 5432 accept'
! has transcoder || open+=$'\n    ip saddr { '"$APP_IPS"$' } tcp dport 8090 accept'
# This server reads strangers' videos. Whoever breaks out of a conversion finds
# no way to the other servers, unless as root, who can delete this: then their
# own firewalls and the SSH keys stand. Port 67 renews the private address.
confined="
  chain output {
    type filter hook output priority filter; policy accept;
    ct state established,related accept
    oif lo accept
    udp dport 67 accept
    ip daddr { 10.0.0.0/8, 100.64.0.0/10, 172.16.0.0/12, 192.168.0.0/16 } reject with icmpx admin-prohibited
  }"
has transcoder || confined=
cat >/etc/nftables.conf <<EOF
table inet host
delete table inet host
table inet host {
  chain input {
    type filter hook input priority filter; policy drop;
    ct state established,related accept
    iif lo accept
    meta l4proto { icmp, ipv6-icmp } accept
    $open
  }$confined
}
EOF
user() { id -u "$1" >/dev/null 2>&1 || useradd --system --no-create-home --shell /usr/sbin/nologin "$1"; }
systemctl enable -q nftables
systemctl reload-or-restart nftables

install -D -m 755 -t /opt/whitespace "$here"/{check,watch}.sh
install -m 644 "$here"/files/whitespace-{check,watch}.* /etc/systemd/system/

# --- Database ---------------------------------------------------------------
if has database; then
  [ -z "$DATABASE_VOLUME" ] || "$here/volume.sh" "$DATABASE_VOLUME"
  install -d -m 750 -o root -g postgres /etc/pgbackrest
  install -m 640 -o root -g postgres /etc/whitespace/{pgbackrest.conf,backup.known_hosts,backup.key.pub} /etc/pgbackrest/
  install -m 400 -o postgres /etc/whitespace/backup.key /etc/pgbackrest/
  ln -sfn /etc/pgbackrest/pgbackrest.conf /etc/pgbackrest.conf
  # A rebuilt server with its old volume: pg_createcluster may refuse what
  # lies there, and the restore replaces it anyway.
  if [ -n "${RESTORE:-}" ] && [ ! -d /etc/postgresql/19/main ] && [ -e /srv/whitespace/postgres ]; then
    mv /srv/whitespace/postgres "/srv/whitespace/postgres.replaced-$(date +%s)"
  fi
  [ -e /srv/whitespace/postgres ] || new=1
  [ -d /etc/postgresql/19/main ] || pg_createcluster 19 main --locale C.UTF-8 -d /srv/whitespace/postgres
  cat >/etc/postgresql/19/main/conf.d/whitespace.conf <<EOF
listen_addresses = '$DATABASE_IP'
archive_mode = on
archive_command = 'pgbackrest --stanza=whitespace archive-push %p'
# At most this many seconds of work are missing from the backups.
archive_timeout = 60
EOF
  {
    echo "local all postgres peer"
    for ip in ${APP_IPS//,/ }; do echo "host whitespace whitespace,ws_ops $ip/32 scram-sha-256"; done
  } >/etc/postgresql/19/main/pg_hba.conf
  mkdir -p /etc/systemd/system/postgresql@.service.d
  # The private address exists only once the network is up.
  printf '[Unit]\nAfter=network-online.target\nWants=network-online.target\nRequiresMountsFor=/srv/whitespace\n' \
    >/etc/systemd/system/postgresql@.service.d/whitespace.conf
  install -m 755 "$here"/{calls,cases,orders,staff-changes,staff-log}.sh /opt/whitespace/
  install -m 644 "$here"/files/whitespace-{database-backup,cases,orders,staff-changes,staff-log}.* /etc/systemd/system/
  systemctl daemon-reload
  if [ -n "${RESTORE:-}" ]; then
    # Only the empty one pg_createcluster made just now.
    [ -z "${new:-}" ] || rm -r /srv/whitespace/postgres
    "$here/restore.sh" database
  else
    systemctl restart postgresql@19-main
    runuser -u postgres -- psql -qv ON_ERROR_STOP=1 -f - <<EOF
SELECT 'CREATE ROLE whitespace LOGIN' WHERE to_regrole('whitespace') IS NULL \gexec
SELECT 'CREATE DATABASE whitespace OWNER whitespace' WHERE NOT EXISTS (SELECT 1 FROM pg_database WHERE datname = 'whitespace') \gexec
ALTER ROLE whitespace PASSWORD '$(cat /etc/whitespace/database.password)';
EOF
    if [ -s /etc/whitespace/ops.password ]; then
      runuser -u postgres -- psql -qAt -v ON_ERROR_STOP=1 -v actions="${WS_OPS_ACTIONS:-off}" whitespace <"$here/ops.sql"
      ops="PASSWORD ''$(cat /etc/whitespace/ops.password)''"
    else
      ops=NOLOGIN
    fi
    runuser -u postgres -- psql -qAt -v ON_ERROR_STOP=1 <<<"SELECT 'ALTER ROLE ws_ops $ops' WHERE to_regrole('ws_ops') IS NOT NULL \gexec"
    runuser -u postgres -- pgbackrest --stanza=whitespace stanza-create
    # The first backup, so the server never runs without one.
    systemctl start whitespace-database-backup.service
  fi
  systemctl enable -q --now whitespace-{database-backup,cases,staff-changes,staff-log}.timer
  # Without a mailbox for authorities there is nothing to ask.
  if [ -s /etc/whitespace/orders.curl ]; then orders=enable; else orders=disable; fi
  systemctl "$orders" -q --now whitespace-orders.timer
fi

# --- The release and its services -------------------------------------------
# The first version of the admin app changes no server, so its token may only
# read. No server has the id asked for, the highest one the provider allows: a
# token that may not write is refused before the provider looks for it.
if has hub && [ -s /etc/whitespace/hetzner.token ] && [ "${WS_OPS_ACTIONS:-off}" = off ]; then
  answer=$(printf 'header = "Authorization: Bearer %s"\n' "$(cat /etc/whitespace/hetzner.token)" |
    curl -s --max-time 20 -o /dev/null -w '%{http_code}' -K - -X POST https://api.hetzner.cloud/v1/servers/9007199254740991/actions/reboot) || true
  case $answer in
  403) ;;
  400 | 404 | 409 | 422)
    echo "setup.sh: the token for ws-ops may write, and so delete every server. Make one that may only read, see \"The servers in the admin app\" in docs/deploy.md" >&2
    exit 1
    ;;
  *) echo "warning: nobody can tell whether the token for ws-ops may only read. The provider answered $answer" >&2 ;;
  esac
fi
services=()
! has hub || services+=(api)
! has worker || services+=(worker)
if [ ${#services[@]} -gt 0 ] || has transcoder; then
  install -d /opt/whitespace/releases
  target=/opt/whitespace/releases/$(cat "$release/VERSION")
  [ "$release" = "$target" ] || { rm -rf "$target.new" && cp -r "$release" "$target.new" && rm -rf "$target" && mv -T "$target.new" "$target"; }
  install -m 644 "$here/files/ws@.service" /etc/systemd/system/
fi
if [ ${#services[@]} -gt 0 ]; then
  # The socket for fetches names both users, also where one of the two runs.
  for name in ws-{api,worker,fetch}; do user "$name"; done
  install -m 644 "$here/files/ws-fetch.nft" /opt/whitespace/
  install -m 644 "$here"/files/ws-fetch{.socket,@.service} /etc/systemd/system/
  for service in "${services[@]}"; do
    install -D -m 644 "$here/files/ws-fetch.conf" "/etc/systemd/system/ws@$service.service.d/fetch.conf"
  done
fi
if has hub; then
  [ -z "$HUB_VOLUME" ] || "$here/volume.sh" "$HUB_VOLUME"
  install -D -m 644 "$here/files/caddy.conf" /etc/systemd/system/caddy.service.d/whitespace.conf
  install -m 644 "$here/files/Caddyfile" /etc/caddy/
  rm -rf /etc/caddy/whitespace
  if [ -s /etc/whitespace/hetzner.token ]; then
    user ws-ops
    install -D -m 644 "$here/files/ops.caddy" /etc/caddy/whitespace/ops.caddy
    install -D -m 644 "$here/files/ws-ops.conf" /etc/systemd/system/ws@ops.service.d/ops.conf # check-allow(email): the name of a unit
  fi
  # Caddy prints its environment to the journal: only what its file names.
  names=$(grep -ohP '\{\$\K\w+' "$here"/files/{Caddyfile,ops.caddy} | sort -u)
  install -m 600 /dev/null /etc/whitespace/caddy.env
  for name in $names; do
    [ -z "${!name:-}" ] || echo "$name=${!name}"
  done >/etc/whitespace/caddy.env
  links=/opt/whitespace/links/.well-known
  rm -rf "$links"
  install -d "$links"
  # The same pages as in apps/mobile/app.config.js. The second entry of each
  # lets the app use the web app's passkeys.
  [ -z "$apple" ] || jq -nc --arg app "${WS_APPLE_PUSH_TEAM_ID:-}.${WS_APPLE_PUSH_TOPIC:-}" \
    '{applinks: {details: [{appIDs: [$app], components: [{"/":"/u/*"}, {"/":"/post-comments/*"}, {"/":"/organisation-page/*"}, {"/":"/project-page/*"}, {"/":"/account-stories/*"}]}]}, webcredentials: {apps: [$app]}}' >"$links/apple-app-site-association"
  [ -z "$android" ] || jq -nc --arg package "${ANDROID_PACKAGE:-}" --arg certs "${ANDROID_CERTS:-}" \
    '[{relation: ["delegate_permission/common.handle_all_urls", "delegate_permission/common.get_login_creds"], target: {namespace: "android_app", package_name: $package, sha256_cert_fingerprints: ($certs / ",")}}]' >"$links/assetlinks.json"
  chmod -R a+rX "$links"
  install -m 644 "$here"/files/whitespace-files-backup.* /etc/systemd/system/
  cat >/etc/ssh/ssh_config.d/whitespace.conf <<EOF
Host whitespace-backup
  HostName $BACKUP_HOST
  Port $BACKUP_PORT
  User $BACKUP_USER
  IdentityFile /etc/whitespace/backup.key
  IdentitiesOnly yes
  UserKnownHostsFile /etc/whitespace/backup.known_hosts
  StrictHostKeyChecking yes
  BatchMode yes
EOF
  cat >/etc/whitespace/restic.env <<EOF
RESTIC_REPOSITORY=sftp:whitespace-backup:$BACKUP_PATH/files
RESTIC_PASSWORD_FILE=/etc/whitespace/restic.password
RESTIC_CACHE_DIR=/var/cache/restic
EOF
  if [ -n "${RESTORE:-}" ]; then "$here/restore.sh" files; fi
  install -d -m 700 -o ws-api -g ws-api /srv/whitespace/files
  install -m 644 "$here"/files/ws-avif{,-decoder}{.socket,@.service} /etc/systemd/system/
  install -D -m 644 "$here/files/ws-avif.conf" /etc/systemd/system/ws@api.service.d/avif.conf # check-allow(email): the name of a unit
fi
if has transcoder; then
  install -m 644 "$here"/files/ws-transcode{.socket,@.service} /etc/systemd/system/
  # Else each job's own network gets the tunnels whose modules are loaded, and
  # the program refuses to work with a network.
  echo 'net.core.fb_tunnels_only_for_init_net = 1' >/etc/sysctl.d/60-whitespace.conf
  systemctl restart systemd-sysctl
fi
systemctl daemon-reload
if has transcoder; then
  # A job that runs goes on. If its ffmpeg has not begun yet, it gets the one
  # of this release.
  ln -sfn "$target" /opt/whitespace/current
  systemctl enable -q ws-transcode.socket
  systemctl restart ws-transcode.socket
fi
if [ ${#services[@]} -gt 0 ]; then
  # The new hub migrates the database, so nothing older may run beside it.
  ! has worker || systemctl stop ws@worker
  ! has hub || systemctl stop ws@ops
  ln -sfn "$target" /opt/whitespace/current
  sockets=(ws-fetch.socket)
  ! has hub || sockets+=(ws-avif{,-decoder}.socket)
  systemctl enable -q "${sockets[@]}"
  systemctl restart "${sockets[@]}"
  started=$(date +%s)
  for service in "${services[@]}"; do systemctl enable -q "ws@$service"; systemctl restart "ws@$service"; done
fi
if has hub; then
  # A start with hosted storage can take 3.5 minutes (README, "Hosted storage"),
  # and a database server set up beside this one first fetches its packages.
  for _ in $(seq 600); do
    ! curl -sf http://127.0.0.1:8080/readyz >/dev/null || break
    sleep 1
  done
  curl -sSf http://127.0.0.1:8080/readyz >/dev/null || { journalctl -n 20 --no-pager -u ws@api >&2; exit 1; }
  systemctl enable -q caddy
  systemctl reload-or-restart caddy
  systemctl start whitespace-files-backup.service
  systemctl enable -q --now whitespace-files-backup.timer
fi
systemctl enable -q --now whitespace-{check,watch}.timer
if has hub && [ -s /etc/whitespace/hetzner.token ]; then
  systemctl enable -q ws@ops
  systemctl restart ws@ops
  timeout 30 sh -c 'until curl -s -o /dev/null http://127.0.0.1:8090/ops/servers; do sleep 1; done' ||
    { journalctl -n 20 --no-pager -u ws@ops >&2; echo "setup.sh: ws-ops does not start. Did setup.sh database run with the new folder?" >&2; exit 1; }
elif has hub; then
  systemctl disable -q --now ws@ops
fi
# Each process says at its start what it can do with its settings, for the
# operator to read here. One that refuses a setting never gets there.
for service in "${services[@]}"; do
  timeout 60 sh -c "until journalctl -q -u ws@$service --since @$started | grep -q 'which parts'; do sleep 1; done" ||
    { journalctl -n 20 --no-pager -u "ws@$service" >&2; exit 1; }
  journalctl -q --no-pager -o cat -u "ws@$service" --since "@$started" | grep -E 'which devices|which parts|no reviewer'
done
echo "done: $roles, release $(cat "$release/VERSION")"
