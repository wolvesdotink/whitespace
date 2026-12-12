-- The records of the posts module: what section 12.2 of
-- docs/protocol/posts.md asks the hub to keep for each post it publishes.
-- Times are whole seconds since the Unix epoch, read from the hub clock of
-- the identity module, the clock that also dates revocations.

-- Every hub media key that signed a publication record of this module,
-- with its encoded verifying key. Rows are never deleted, so a key that
-- signed a stored record stays recorded after the hub moves to a new key.
CREATE TABLE media_keys (
    key_id bytea PRIMARY KEY CHECK (octet_length(key_id) = 32),
    verifying_key bytea NOT NULL,
    first_used_at bigint NOT NULL CHECK (first_used_at >= 0)
);

-- One row for every post id the hub published. A deleted post keeps its
-- row, without its envelope and record, so its id is never published
-- again (section 12.1). received_at stays because a retry of a deleted
-- post is verified with it before it is refused.
--
-- A writer of a row first takes the transaction-scoped advisory lock of
-- its post id, so one post id has one writer at a time.
CREATE TABLE posts (
    post_id bytea PRIMARY KEY CHECK (octet_length(post_id) = 33),
    account bytea NOT NULL CHECK (octet_length(account) = 16),
    received_at bigint NOT NULL CHECK (received_at >= 0),
    published_at bigint NOT NULL CHECK (published_at >= received_at),
    deleted boolean NOT NULL DEFAULT false,
    -- The post envelope exactly as received, and the key id it names.
    envelope bytea,
    signer_key_id bytea CHECK (octet_length(signer_key_id) = 32),
    -- The publication record envelope and the hub media key that signed it.
    record bytea,
    media_key_id bytea REFERENCES media_keys (key_id),
    -- The device key that signed the request asking for publication. The
    -- request's account is the post's account.
    request_key_id bytea CHECK (octet_length(request_key_id) = 32),
    CHECK (deleted = (envelope IS NULL)),
    CHECK (
        (envelope IS NULL) = (signer_key_id IS NULL)
        AND (envelope IS NULL) = (record IS NULL)
        AND (envelope IS NULL) = (media_key_id IS NULL)
        AND (envelope IS NULL) = (request_key_id IS NULL)
    )
);

-- A creator's posts and the following feed, newest first by publication
-- time, ties broken by post id.
CREATE INDEX posts_by_account ON posts (account, published_at DESC, post_id DESC)
    WHERE NOT deleted;
