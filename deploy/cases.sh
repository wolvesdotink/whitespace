#!/bin/bash
# Posts one line to ALERT_URL when a case or a complaint waits for a moderator
# that the last alert did not count, when a waiting case gets its first report
# as against the law or as a danger, when an order of an authority has no
# answer a day after its entry, and again a day after the last alert. The line
# holds four numbers and a yes or no for each of these two, nothing of a case
# or a person. The dangers are the categories that the queue puts first. The
# last counts the orders for information after which an owner has to tell the
# person or enter a new day of silence: the hub never tells by itself.
# Rings the people on call, as calls.sh says, while an order is not decided:
# whoever entered it moved its mail, and orders.sh is silent then. Rings them
# also while a post or a story is withheld that shows a picture on a list of
# known pictures of child abuse, from the moment it was.
# Runs as postgres, from whitespace-cases.timer on the database server.
set -euo pipefail
# shellcheck source=calls.sh
. "${0%/*}/calls.sh"
cd "$STATE_DIRECTORY"
# A new database has no tables until the hub's first start has made them, and
# one that replays its log shows cases that are long decided.
psql -qAt -v ON_ERROR_STOP=1 -v now="$now" whitespace >rows <<'SQL'
SELECT pg_is_in_recovery() OR num_nulls(to_regclass('moderation.cases'), to_regclass('moderation.orders'),
  to_regclass('moderation.reports'), to_regclass('moderation.complaints'),
  to_regclass('moderation.known_images'), to_regclass('moderation.information_given')) > 0 AS early \gset
\if :early
\quit
\endif
SELECT 'case ' || seq || CASE WHEN EXISTS (
    SELECT FROM moderation.reports r WHERE r.case_id = c.case_id
      AND r.category IN ('child_sexual_abuse', 'violence_or_threat', 'self_harm')
  ) THEN ' danger' ELSE '' END || CASE WHEN EXISTS (
    SELECT FROM moderation.reports r WHERE r.case_id = c.case_id AND r.ground = 'illegal'
  ) THEN ' illegal' ELSE '' END
FROM moderation.cases c WHERE state = 'open'
UNION ALL SELECT 'complaint ' || seq FROM moderation.complaints WHERE state = 'open'
UNION ALL SELECT concat_ws(' ', 'undecided', seq, received_at, entered_at) FROM moderation.orders o
WHERE EXISTS (SELECT FROM moderation.ordered n JOIN moderation.cases c USING (case_id)
              WHERE n.order_id = o.order_id AND c.state = 'open')
  -- Read this way, a database whose hub does not know the end of an order yet answers too.
  AND to_jsonb(o) ->> 'ended' IS NULL
UNION ALL SELECT concat_ws(' ', 'matched', 'match' || seq, min(held_at))
FROM moderation.cases JOIN moderation.known_images USING (case_id)
WHERE state = 'open' GROUP BY seq
-- An order needs no answer if it no longer holds, or if no authority wrote it.
-- A moderator says that of the whole order, or of each case it has.
UNION ALL SELECT 'unanswered ' || seq FROM moderation.orders o
WHERE answered_at IS NULL AND entered_at <= :now - 86400 AND to_jsonb(o) ->> 'ended' IS NULL
  AND NOT EXISTS (SELECT FROM moderation.ordered n JOIN moderation.cases c USING (case_id)
                  WHERE n.order_id = o.order_id AND c.state = 'open')
  AND (SELECT bool_and(d.not_followed IS NOT DISTINCT FROM 'not_an_order')
       FROM moderation.ordered n JOIN moderation.decisions d USING (case_id)
       WHERE n.order_id = o.order_id) IS NOT TRUE
UNION ALL SELECT 'unanswered information' || seq FROM moderation.information_orders
WHERE answered_at IS NULL AND entered_at <= :now - 86400
UNION ALL SELECT 'untold ' || seq FROM moderation.information_orders o
WHERE answered_at IS NOT NULL AND told_at IS NULL AND coalesce(silent_until, 0) <= :now
  AND EXISTS (SELECT FROM moderation.information_given g WHERE g.order_id = o.order_id AND account IS NOT NULL);
SQL
failed=0
while read -r kind seq received entered; do
  [ "$kind" = undecided ] || [ "$kind" = matched ] || continue
  this=$(call "$received" "$now")
  # Whoever entered an order is awake, so its calls begin with the next one.
  [ "$kind" = undecided ] && [ "$this" = "$(call "$received" "$entered")" ] || echo "$seq $received $this"
done <rows >due
what="orders of authorities"
! grep -q '^match' due || what="matches with a list of known pictures"
! grep -q '^match' due || ! grep -q '^[0-9]' due || what="orders of authorities and matches with a list of known pictures"
# Without a mailbox for authorities nobody is on call. The case is in the
# alert below all the same, whether these calls arrive or not.
WAKE_URLS=${WAKE_URLS:-}
ring "$what wait for a decision" || failed=1
grep -Ev '^(undecided|matched) ' rows >now || exit "$failed"
# What the last alert counted; its age is the alert's. A clock that was set
# back leaves it younger than now, and then its age says nothing.
[ -e told ] || : >told
if grep -qvxFf told now || [ -n "$(find told -mmin +1439)" ] || [ told -nt now ]; then
  illegal=no
  ! grep -q ' illegal$' now || illegal=yes
  danger=no
  ! grep -q ' danger' now || danger=yes
  curl -fsS --max-time 20 -o /dev/null --data-raw "$(hostname): waiting for a moderator: cases $(grep -c '^case ' now), complaints $(grep -c '^complaint ' now); reported as a danger to a child, to life or to safety: $danger; reported as against the law: $illegal; orders without an answer for a day: $(grep -c '^unanswered ' now); orders after which a person is to be told: $(grep -c '^untold ' now)" "$ALERT_URL"
  # Only once it arrived: a failed alert is tried again at the next run.
  mv now told
fi
exit "$failed"
