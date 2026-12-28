#!/bin/bash
# Posts one line to ALERT_URL for each change of staff in the staff log: who
# was enrolled, given other roles, given a key or revoked, by whom and when. A
# stolen owner session can do all of that, and nobody would look. A line holds
# staff ids and the short ids of keys, as the admin app shows them, and the
# hub knows no name. The file `told` holds the number of the last entry that
# was told: a line that did not arrive is tried again at the next run, before
# any later one.
# Runs as postgres, from whitespace-staff-changes.timer on the database server.
set -euo pipefail
cd "$STATE_DIRECTORY"
ask() { psql -qAt -v ON_ERROR_STOP=1 "$@" whitespace; }
upto() { echo "$1" >told.new && mv told.new told; }

# One that replays its log shows an old state.
[ "$(ask <<<'SELECT pg_is_in_recovery()')" = f ] || exit 0
# A new database has no tables until the hub's first start has made them.
if [ "$(ask <<<"SELECT to_regclass('staff.log') IS NULL")" = t ]; then upto 0 && exit; fi
newest=$(ask <<<'SELECT coalesce(max(seq), 0) FROM staff.log')
# A server set up anew with an old database tells what comes from now on, and
# so does one whose database lost its last entries.
[ -s told ] && [ "$(<told)" -le "$newest" ] || upto "$newest"
# The roles are those of the moment, not of the change.
ask -v told="$(<told)" -v newest="$newest" >now <<'SQL'
SELECT seq, coalesce('member ' || encode(actor, 'hex'), 'the hub') || CASE action
    WHEN 'enrol_first_owner' THEN ' enrolled the first owner '
    WHEN 'enrol_member' THEN ' enrolled member '
    WHEN 'add_key' THEN ' added key ' || left(encode(resource, 'hex'), 8) || ' to member '
    WHEN 'set_roles' THEN ' changed the roles of member '
    WHEN 'revoke_key' THEN ' revoked key ' || left(encode(resource, 'hex'), 8) || ' of member '
    WHEN 'revoke_member' THEN ' revoked member ' END
  || coalesce(encode(m.staff, 'hex'), 'nobody knows') || ' at '
  || to_char(to_timestamp(at) AT TIME ZONE 'UTC', 'YYYY-MM-DD HH24:MI') || ' UTC, now '
  || CASE WHEN m.revoked_at IS NOT NULL THEN 'revoked' ELSE coalesce(
    (SELECT string_agg(role, ', ' ORDER BY role) FROM staff.roles r WHERE r.staff = m.staff), 'without a role') END
FROM staff.log
LEFT JOIN staff.keys k ON action IN ('add_key', 'revoke_key') AND k.key_id = resource
LEFT JOIN staff.members m ON m.staff = coalesce(k.staff, resource)
WHERE seq > :told AND seq <= :newest
  AND action IN ('enrol_first_owner', 'enrol_member', 'add_key', 'set_roles', 'revoke_key', 'revoke_member')
ORDER BY seq;
SQL
while IFS='|' read -r seq line; do
  curl -fsS --max-time 20 -o /dev/null --data-raw "$(hostname): staff: $line. Was it none of you? See \"When staff was changed\" in docs/deploy.md" "$ALERT_URL"
  upto "$seq"
done <now
upto "$newest"
