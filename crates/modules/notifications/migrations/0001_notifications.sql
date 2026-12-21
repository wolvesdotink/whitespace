-- Each account's notifications: pointers to something done to the account
-- or decided about it, which the account reads at GET /notifications/mine.
-- A row holds no content of its own, only what it points to.
--
-- seq counts per account, so an id tells the account nothing about other
-- accounts. A writer takes the transaction-scoped advisory lock of the
-- account first, so seq grows in commit order and a device that asks for
-- what is newer than the last id it showed misses nothing.
--
-- The writer keeps the newest 500 rows of an account and removes older
-- ones in the same transaction (see the crate README).
CREATE TABLE notifications (
    account bytea NOT NULL CHECK (octet_length(account) = 16),
    seq bigint NOT NULL CHECK (seq > 0),
    -- What happened, and the id of what it points to: for post_removed the
    -- case id of the decision, whose statement of reasons the account reads
    -- at GET /moderation/statements.
    kind text NOT NULL CHECK (kind IN ('post_removed')),
    subject bytea NOT NULL,
    -- When it happened, in seconds since the Unix epoch.
    made_at bigint NOT NULL CHECK (made_at >= 0),
    PRIMARY KEY (account, seq),
    -- One notification per thing that happened, also when its event is
    -- delivered again.
    UNIQUE (account, kind, subject),
    CHECK (kind <> 'post_removed' OR octet_length(subject) = 16)
);
