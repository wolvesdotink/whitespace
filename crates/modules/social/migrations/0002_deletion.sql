-- Account deletion.

-- Events published before the outbox recorded the accounts an event names.
-- Each topic of this module names two accounts, "follower" and "followee",
-- and both are recorded. So the erasure of either account finds and
-- removes these events and their deliveries, whatever state the
-- deliveries are in. The deliveries stay as they were.
INSERT INTO ws_core.event_accounts (event_id, account)
SELECT e.id, decode(e.payload ->> f.name, 'hex')
FROM ws_core.events e
CROSS JOIN (VALUES ('follower'), ('followee')) AS f (name)
WHERE e.topic IN ('social.followed', 'social.unfollowed', 'social.follower_removed')
    AND e.payload ->> f.name ~ '^[0-9a-f]{32}$'
ON CONFLICT DO NOTHING;

-- The erasure of an account removes the follows that point to it, in
-- pages ordered by follower. The unique index (followee,
-- follower_position) orders the followers by position, so it cannot read
-- such a page without visiting every follower of the account. This index
-- reads each page in one bounded range scan.
CREATE INDEX follows_by_followee_follower ON follows (followee, follower);
