-- The records of the stories module: each story the hub published, until
-- it ends. Times are whole seconds since the Unix epoch, read from the hub
-- clock of the identity module, the clock that also dates revocations.
--
-- A story ends at published_at plus 86400 (section 8 of
-- docs/protocol/stories.md). From then on no route but the
-- owner's own export serves the row, and the worker's task removes it. A deleted story keeps its row, without its
-- envelope and record, until the same time: its id must not be published
-- again, and from its end on the freshness rule of section 8.3 refuses it
-- without a row (see the crate README).
--
-- A writer of a row first takes the transaction-scoped advisory lock of
-- its story id, so one story id has one writer at a time.
CREATE TABLE stories (
    story_id bytea PRIMARY KEY CHECK (octet_length(story_id) = 33),
    account bytea NOT NULL CHECK (octet_length(account) = 16),
    -- P: the hub received and published the story at this time, and its
    -- record states it as both.
    published_at bigint NOT NULL CHECK (published_at >= 0),
    deleted boolean NOT NULL DEFAULT false,
    -- The story envelope exactly as received, the key id it names, and the
    -- publication record envelope the hub media key signed.
    envelope bytea,
    signer_key_id bytea CHECK (octet_length(signer_key_id) = 32),
    record bytea,
    CHECK (deleted = (envelope IS NULL)),
    CHECK ((envelope IS NULL) = (signer_key_id IS NULL) AND (envelope IS NULL) = (record IS NULL))
);

-- An account's live stories, newest first, the export, and the erasure of
-- an account.
CREATE INDEX stories_by_account ON stories (account, published_at DESC);
-- The worker's removal of ended rows.
CREATE INDEX stories_by_end ON stories (published_at);
