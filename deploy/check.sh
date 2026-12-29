#!/bin/bash
# Says once a day what is overdue on this server and posts it to ALERT_URL:
# a background step that stopped for good, a disk that fills up, a volume that
# is not there, a backup older than a day, a certificate close to its end, a
# mail to the address for authorities that was taken for spam.
# Exits with 1 then, so `systemctl --failed` shows it too. watch.sh looks
# every five minutes for what cannot wait that long.
set -uo pipefail
# shellcheck source=site.example.env
. /etc/whitespace/site.env
# NOW lets a drill ask what will be overdue on another day.
now=${NOW:-$(date +%s)}
late=()
# Whether the time $1 lies before now plus $2 hours.
before() { [ "${1:-0}" -lt $((now + $2 * 3600)) ]; }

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
  for host in "$HUB_HOST" "$APP_HOST" "$ADMIN_HOST" ${OPS_HOST:+"$OPS_HOST"}; do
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
  # One that failed three times is given up. If none was made beside it, the
  # fault is in the service and not in the video.
  spoiled=$(cd / && runuser -u postgres -- psql -Atc "SELECT count(*) FILTER (WHERE state = 'stopped' AND tries > 2) > 0 AND count(*) FILTER (WHERE state = 'done') = 0 FROM media.renditions WHERE begun_at > now() - interval '1 day'" whitespace) || spoiled=
  [ "$spoiled" != t ] || late+=("no video of the last day got its smaller versions, and the hub gave up at least one")
  [ "$dead" = 0 ] || late+=("$dead background steps stopped for good and wait for you")
  # The hub's emails since yesterday. A code nobody got can be asked for again.
  while IFS='|' read -r count what; do
    [ "$count" = 0 ] || late+=("$count emails of the hub $what")
  done < <(cd / && runuser -u postgres -- psql -Atc "
    SELECT COALESCE(sum(held_back), 0), 'were held back since yesterday: the ceiling WS_MAIL_PER_DAY is reached'
      FROM identity.mail_days WHERE day >= $now / 86400 - 1
    UNION ALL SELECT COALESCE(sum(dropped), 0), 'never went out since yesterday: look at the worker''s log'
      FROM identity.mail_days WHERE day >= $now / 86400 - 1
    UNION ALL SELECT count(*), 'wait for more than an hour: look at the worker''s log'
      FROM identity.mails WHERE happened_at < $now - 3600" whitespace || echo "an unknown number of|wait")
fi
# The mail provider's filter can take an order for spam.
if [ -s /etc/whitespace/orders.curl ] && [ -n "${ORDERS_SPAM:-}" ]; then
  spam=$(curl -fsS --max-time 20 -K /etc/whitespace/orders.curl --url "${ORDERS_MAILBOX%/*}/$ORDERS_SPAM" \
    -X "SEARCH SINCE $(LC_ALL=C date -d "@$((now - 86400))" +%d-%b-%Y)" | tr -d '\r' | sed -n 's/^\* SEARCH *//p') ||
    late+=("nobody can tell whether an order lies in the folder $ORDERS_SPAM of the mailbox for authorities")
  [ -z "$spam" ] || late+=("mails to the address for authorities that came since yesterday and lie in the folder $ORDERS_SPAM: $(wc -w <<<"$spam"). One can be an order")
fi

[ ${#late[@]} -gt 0 ] || exit 0
for line in "${late[@]}"; do
  echo "$line"
  curl -fsS --max-time 20 -o /dev/null --data-raw "$(hostname): $line" "$ALERT_URL"
done
exit 1
