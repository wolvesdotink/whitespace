-- What the review decided of each comment it did not publish, for the
-- statement of reasons its writer reads. Written with the verdict, and kept
-- after the comment is gone for as long as src/store/moderation.rs says. It
-- names no post and no account but the writer's. Comments reviewed before
-- this migration have no row, since the time of their verdict was not stored.
CREATE TABLE comments.review_decisions (
    comment_id bytea PRIMARY KEY CHECK (octet_length(comment_id) = 33),
    account bytea NOT NULL CHECK (octet_length(account) = 16),
    verdict text NOT NULL CHECK (verdict IN ('rephrase', 'held', 'unreviewable')),
    reason text,
    decided_at bigint NOT NULL,
    CHECK ((verdict = 'unreviewable') = (reason IS NULL))
);

CREATE INDEX review_decisions_by_account
    ON comments.review_decisions (account, decided_at DESC, comment_id DESC);

-- The writer of a comment that could not be reviewed can ask a person too.
ALTER TABLE comments.comments
    DROP CONSTRAINT comments_appeal_check,
    ADD CONSTRAINT comments_appeal_check CHECK (
        appeal IS NULL
        OR (appeal IN ('open', 'rejected') AND state IN ('held', 'rephrase', 'unreviewable')));
