#!/bin/bash
# Keeps the head of the staff log in a file of root, which no change in the
# database reaches, and looks whether the log still says what it said then.
# A line of the file `heads` is the time, the seq and the hash of the newest
# entry, as the admin app shows them, and the SHA-256 of all entries up to it.
# Each run compares the last line, and adds one if the log has grown. Once an
# entry was changed or removed it fails and adds none, until somebody has moved
# the file away. `staff-log.sh compare` looks at every line and says between
# which two the log was changed, see "When the staff log was changed" in
# docs/deploy.md.
# Runs as root from whitespace-staff-log.timer on the database server.
set -euo pipefail
cd "${STATE_DIRECTORY:-/var/lib/whitespace-staff-log}"
ask() { (cd / && runuser -u postgres -- psql -qAt -v ON_ERROR_STOP=1 whitespace -c "$1"); }

# One that replays its log shows an old state.
[ "$(ask 'SELECT pg_is_in_recovery()')" = f ] || exit 0
touch heads
# A new database has no tables until the hub's first start has made them.
[ -s heads ] || [ "$(ask "SELECT to_regclass('staff.log') IS NULL")" = f ] || exit 0
log=$(mktemp)
trap 'rm "$log"' EXIT
# The entries count from 1 without a gap, so entry n stands on line n.
ask "SELECT seq, at, encode(actor, 'hex'), action, encode(resource, 'hex'), encode(previous, 'hex'),
  encode(hash, 'hex') FROM staff.log ORDER BY seq" >"$log"
sum() { head -n "$1" "$log" | sha256sum | cut -d' ' -f1; }

if [ "${1:-}" = compare ]; then
  before="its beginning"
  while read -r at seq head kept; do
    [ "$(sum "$seq")" = "$kept" ] || { echo "changed between $before and entry $seq of $at, whose hash was $head"; exit 1; }
    before="entry $seq of $at"
  done <heads
  echo "the log says what it said, up to $before"
  exit
fi

read -r _ seq _ kept < <(tail -n 1 heads) || seq=0
if [ "$seq" != 0 ] && [ "$(sum "$seq")" != "$kept" ]; then
  echo "an entry of the staff log up to $seq was changed or removed: run /opt/whitespace/staff-log.sh compare"
  exit 1
fi
newest=$(wc -l <"$log")
[ "$newest" -gt "$seq" ] || exit 0
echo "$(date -u +%FT%TZ) $newest $(tail -n 1 "$log" | cut -d'|' -f7) $(sum "$newest")" >>heads
