#!/bin/bash
# Says what is overdue on this server and posts it to ALERT_URL: a service
# or a background step that failed, a disk that fills up, a volume that is
# not there, a backup older than a day, a certificate close to its end.
# Exits with 1 then, so `systemctl --failed` shows it too.
set -uo pipefail
# shellcheck source=site.example.env
. /etc/whitespace/site.env
# NOW lets a drill ask what will be overdue on another day.
now=${NOW:-$(date +%s)}
late=()
# Whether the time $1 lies before now plus $2 hours.
before() { [ "${1:-0}" -lt $((now + $2 * 3600)) ]; }

mapfile -t failed < <(systemctl list-units --failed --plain --no-legend | awk '$1 != "whitespace-check.service" { print $1 }')
[ ${#failed[@]} -eq 0 ] || late+=("failed: ${failed[*]}")
# systemd never calls a service failed that it starts again and again.
for unit in ws@api ws@worker caddy postgresql@19-main nftables whitespace-{files-backup,database-backup,cases}.timer; do
  systemctl is-enabled -q "$unit" 2>/dev/null || continue
  since=$(date -d "$(systemctl show -P ActiveEnterTimestamp "$unit")" +%s) restarts=$(systemctl show -P NRestarts "$unit")
  if ! systemctl is-active -q "$unit"; then
    late+=("$unit is not running")
  elif [ "${restarts:-0}" -gt 0 ] && [ $(($(date +%s) - since)) -lt 60 ]; then
    late+=("$unit was started again within the last minute")
  fi
done

# volume.sh writes that line where a volume is configured.
! grep -q ' /srv/whitespace ' /etc/fstab || mountpoint -q /srv/whitespace || late+=("the volume is not mounted")
for disk in / /srv/whitespace; do
  mountpoint -q "$disk" || continue
  full=$(df --output=pcent "$disk" 2>/dev/null | tr -dc 0-9)
  [ "${full:-101}" -le "${DISK_WARN_PERCENT:-80}" ] || late+=("$disk is ${full:-an unknown} percent full")
done
if [ -d /etc/whitespace/certificates ]; then
  for role in media directory grant; do
    # Ten days before the end: a third of a certificate's 30.
    end=$(/opt/whitespace/current/bin/ws-rootkey show "/etc/whitespace/certificates/$role.cert" \
      /opt/whitespace/current/root.public | sed -n 's/^valid until //p')
    ! before "$end" 240 || late+=("the $role key's certificate ends on $(date -d "@${end:-0}" +%F): run keys.sh certify")
  done
  for host in "$HUB_HOST" "$APP_HOST" "$ADMIN_HOST"; do
    end=$(openssl s_client -connect 127.0.0.1:443 -servername "$host" </dev/null 2>/dev/null | openssl x509 -noout -enddate 2>/dev/null | cut -d= -f2)
    ! before "$(date -d "${end:-1970-01-01}" +%s)" "${TLS_WARN_HOURS:-240}" || late+=("the TLS certificate of $host ends on ${end:-an unknown day}")
  done
  last=$(set -a && . /etc/whitespace/restic.env && restic snapshots --no-lock --json latest | jq -r '.[-1].time // "1970-01-01"')
  ! before "$(date -d "${last:-1970-01-01}" +%s)" -24 || late+=("the last backup of the files is from ${last:-an unknown time}")
fi
if [ -d /etc/pgbackrest ]; then
  last=$(runuser -u postgres -- pgbackrest --stanza=whitespace info --output=json | jq '.[0].backup[-1].timestamp.stop // 0')
  ! before "$last" -26 || late+=("the last backup of the database is from $(date -d "@${last:-0}" -Is)")
  # Writes to the log and waits until the backups hold it.
  runuser -u postgres -- pgbackrest --stanza=whitespace check >/dev/null || late+=("the database's log does not reach the backups")
  # Such as a step of an account's deletion, see docs/data-export-and-deletion.md.
  dead=$(cd / && runuser -u postgres -- psql -Atc "SELECT count(*) FROM ws_core.deliveries WHERE status = 'dead'" whitespace) || dead="an unknown number of"
  [ "$dead" = 0 ] || late+=("$dead background steps stopped for good and wait for you")
fi

[ ${#late[@]} -gt 0 ] || exit 0
for line in "${late[@]}"; do
  echo "$line"
  curl -fsS --max-time 20 -o /dev/null --data-raw "$(hostname): $line" "$ALERT_URL"
done
exit 1
