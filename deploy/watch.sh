#!/bin/bash
# Tells ALERT_URL once when a fault begins and once when it is over: a
# service or a background step that failed, a hub that does not answer at its
# public address, a comment that waits for its review for more than an hour, a
# video that waits as long for its smaller versions, a picture that waits as
# long for the list of known pictures, payments that do not add up, an objection
# to a paid part that nobody decides.
# Runs as root from whitespace-watch.timer, on every server. check.sh says
# once a day what is slow to look at.
set -uo pipefail
# shellcheck source=site.example.env
. /etc/whitespace/site.env
cd "$STATE_DIRECTORY" || exit

# A line for each fault there is now, the same words for as long as it lasts.
look() {
  {
    systemctl list-units --failed --plain --no-legend | awk '{ sub(/\.service$/, "", $1); print $1 }'
    # systemd never calls a service failed that it starts again and again. One
    # that fails once in five minutes is one fault, not a new one at each look.
    for unit in ws@api ws@worker ws@ops caddy postgresql@19-main nftables ws-{fetch,avif,avif-decoder,transcode}.socket whitespace-{files-backup,database-backup,cases,orders,staff-changes,staff-log,check}.timer; do
      systemctl is-enabled -q "$unit" 2>/dev/null || continue
      since=$(date -d "$(systemctl show -P ActiveEnterTimestamp "$unit")" +%s) restarts=$(systemctl show -P NRestarts "$unit")
      systemctl is-active -q "$unit" && { [ "${restarts:-0}" = 0 ] || [ $(($(date +%s) - since)) -ge 300 ]; } || echo "$unit"
    done
    # check.sh fails when something is overdue, and has said so.
  } | grep -vx whitespace-check | sort -u | sed 's/$/ failed or does not run/'
  # The answer comes from the database, so this asks for both.
  curl -fsS --max-time 30 -o /dev/null "https://$HUB_HOST/costs/months?limit=1" || echo "https://$HUB_HOST does not answer"
  [ -d /etc/pgbackrest ] || return 0
  # The payments module writes a line for each fault it found. Those it told
  # are not over because nobody can read them.
  (cd / && runuser -u postgres -- psql -qAt -v ON_ERROR_STOP=1 whitespace <<'SQL'
SELECT pg_is_in_recovery() OR to_regclass('payments.reconciled') IS NULL AS early \gset
\if :early
\quit
\endif
SELECT unnest(alerts) FROM payments.reconciled
UNION ALL SELECT 'payments: the ledger was not compared with the provider for more than a day'
  FROM payments.reconciled
  WHERE coalesce(read_at, (SELECT min(opened_at) FROM payments.payments)) < extract(epoch FROM now()) - 86400;
SQL
  ) || { echo "nobody can tell whether the payments add up" && grep '^payments: ' told; }
  # The other side has seven days to answer. The money goes back without a
  # decision 83 days after it was paid.
  waits=$(cd / && runuser -u postgres -- psql -qAt -v ON_ERROR_STOP=1 whitespace <<'SQL'
SELECT pg_is_in_recovery() OR num_nulls(to_regclass('collaborations.objections'),
  to_regclass('payments.parts')) > 0 AS early \gset
\if :early
\quit
\endif
SELECT EXISTS (
  SELECT FROM collaborations.objections o JOIN payments.parts p USING (request, part)
  WHERE o.decided_at IS NULL AND p.stage = 'objected' AND NOT p.ended
    AND o.objected_at < extract(epoch FROM now()) - 10 * 86400);
SQL
  ) || echo "nobody can tell whether an objection waits for a decision"
  [ "$waits" != t ] || echo "an objection to a paid part waits for a decision for more than ten days"
  # A job that no server takes is put off for longer each time, for the tenth
  # time after about an hour (`Progress::Postponed` in the media module).
  if [ -n "${WS_TRANSCODER_URLS:-}" ]; then
    waits=$(cd / && runuser -u postgres -- psql -qAt -v ON_ERROR_STOP=1 whitespace <<'SQL'
SELECT pg_is_in_recovery() OR to_regclass('media.renditions') IS NULL AS early \gset
\if :early
\quit
\endif
SELECT EXISTS (SELECT FROM media.renditions WHERE state = 'working' AND postponed >= 10);
SQL
    ) || echo "nobody can tell whether videos wait for their smaller versions"
    [ "$waits" != t ] || echo "a video waits for its smaller versions for more than an hour"
  fi
  # Shield did not answer, or never does about this picture. The content shows.
  if [ -n "${WS_SHIELD_USER:-}" ]; then
    waits=$(cd / && runuser -u postgres -- psql -qAt -v ON_ERROR_STOP=1 whitespace <<'SQL'
SELECT pg_is_in_recovery() OR to_regclass('media.known_images') IS NULL AS early \gset
\if :early
\quit
\endif
SELECT EXISTS (SELECT FROM media.known_images WHERE state = 'waiting' AND since < now() - interval '1 hour');
SQL
    ) || echo "nobody can tell whether pictures wait for the list of known pictures"
    [ "$waits" != t ] || echo "a picture waits for the list of known pictures for more than an hour"
  fi
  # Without a reviewer every comment waits, and ws-worker says so at its start.
  [ -n "${WS_REVIEWER_URL:-}" ] || return 0
  # The last conditions are those of the comments' queue (`may_publish`): the
  # review puts such a comment off, however well it works. A post for followers
  # counts as closed here, also for a comment of a follower.
  waits=$(cd / && runuser -u postgres -- psql -qAt -v ON_ERROR_STOP=1 whitespace <<'SQL'
SELECT pg_is_in_recovery() OR num_nulls(to_regclass('comments.closed_posts'),
  to_regclass('posts.posts'), to_regclass('social.blocks')) > 0 AS early \gset
\if :early
\quit
\endif
SELECT EXISTS (
  SELECT FROM comments.comments c JOIN posts.posts p USING (post_id),
    floor(extract(epoch FROM now()) - 3600) AS hour_ago
  WHERE c.state = 'waiting' AND c.received_at < hour_ago
    AND (c.failed_reviews > 0 OR c.review_after < hour_ago)
    AND NOT p.deleted AND p.withheld_by IS NULL
    AND NOT EXISTS (SELECT FROM comments.closed_posts x WHERE x.post_id = c.post_id)
    AND NOT EXISTS (SELECT FROM social.blocks b
      WHERE (b.blocker, b.blocked) IN ((c.account, c.post_account), (c.post_account, c.account))));
SQL
  ) || echo "nobody can tell whether comments wait for their review"
  [ "$waits" != t ] || echo "a comment waits for its review for more than an hour"
}

touch told
look >now
if grep -qvxFf told now; then
  # A restart or an update is over by then. AGAIN is for the proof.
  sleep "${AGAIN:-60}"
  look | grep -xFf <(cat told now) >again
  mv again now
fi
# What is not told is tried again at the next run.
tell() { curl -fsS --max-time 20 -o /dev/null --data-raw "$(hostname): $1" "$ALERT_URL" || { failed=1 && false; }; }
while read -r fault; do
  tell "$fault" && echo "$fault" >>told
done < <(grep -vxFf told now)
while read -r fault; do
  # A step that failed and runs again is neither failed nor over.
  [ "$(systemctl show -P ActiveState -- "${fault%% *}" 2>/dev/null)" != activating ] || continue
  tell "over: $fault" && { grep -vxF -- "$fault" told >rest; mv rest told; }
done < <(grep -vxFf now told)
exit "${failed:-0}"
