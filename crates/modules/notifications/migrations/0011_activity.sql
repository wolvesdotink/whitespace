-- What another account did: a comment under one of the account's posts, a
-- follow, and an organisation's invitation. The subject is the post id, 33
-- bytes, the follower, and the invitation id.
--
-- The list of kinds holds account_closed and organisation_removed, which
-- the migrations 9 and 10 add.
ALTER TABLE notifications
    DROP CONSTRAINT notifications_kind_check,
    ADD CONSTRAINT notifications_kind_check
        CHECK (kind IN ('post_removed', 'report_decided', 'comment_removed',
                        'complaint_decided', 'story_removed', 'profile_removed',
                        'account_suspended', 'account_closed', 'organisation_removed',
                        'post_commented', 'followed', 'organisation_invited')),
    ADD CONSTRAINT activity_subject
        CHECK (octet_length(subject) = CASE kind WHEN 'post_commented' THEN 33 ELSE 16 END);

-- The deletion of a follower.
CREATE INDEX notifications_by_follower ON notifications (subject) WHERE kind = 'followed';

-- The last seq given out in each account's list. Its newest row can go with
-- the follower it names, and a later one must still get a higher seq, or a
-- device that asks for what is newer than the last id it showed misses it.
-- A writer holds this row until it commits, so seq grows in commit order.
CREATE TABLE last_ids (
    account bytea PRIMARY KEY CHECK (octet_length(account) = 16),
    seq bigint NOT NULL CHECK (seq > 0)
);
INSERT INTO last_ids SELECT account, max(seq) FROM notifications GROUP BY account;
