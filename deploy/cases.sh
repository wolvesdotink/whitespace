#!/bin/bash
# Posts one line to ALERT_URL when a case or a complaint waits for a
# moderator that the last alert did not count, when a waiting case gets its
# first report as against the law, and again a day after the last alert. The
# line holds two numbers and that yes or no, nothing of a case or a person.
# Runs as postgres, from whitespace-cases.timer on the database server.
set -euo pipefail
cd "$STATE_DIRECTORY"
# A new database has no tables until the hub's first start has made them, and
# one that replays its log shows cases that are long decided.
psql -qAt -v ON_ERROR_STOP=1 whitespace >now <<'SQL'
SELECT pg_is_in_recovery() OR num_nulls(to_regclass('moderation.cases'),
  to_regclass('moderation.reports'), to_regclass('moderation.complaints')) > 0 AS early \gset
\if :early
\quit
\endif
SELECT 'case ' || seq || CASE WHEN EXISTS (
    SELECT FROM moderation.reports r WHERE r.case_id = c.case_id AND r.ground = 'illegal'
  ) THEN ' illegal' ELSE '' END
FROM moderation.cases c WHERE state = 'open'
UNION ALL SELECT 'complaint ' || seq FROM moderation.complaints WHERE state = 'open';
SQL
[ -s now ] || exit 0
# What the last alert counted; its age is the alert's. A clock that was set
# back leaves it younger than now, and then its age says nothing.
[ -e told ] || : >told
if grep -qvxFf told now || [ -n "$(find told -mmin +1439)" ] || [ told -nt now ]; then
  illegal=no
  ! grep -q ' illegal$' now || illegal=yes
  curl -fsS --max-time 20 -o /dev/null --data-raw "$(hostname): waiting for a moderator: cases $(grep -c '^case ' now), complaints $(grep -c '^complaint ' now); reported as against the law: $illegal" "$ALERT_URL"
  # Only once it arrived: a failed alert is tried again at the next run.
  mv now told
fi
