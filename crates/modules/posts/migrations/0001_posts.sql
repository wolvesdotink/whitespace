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

-- The publication counter: one row whose value is the sequence number of
-- the latest publication. A publication locks it before it reads the hub
-- clock and holds the row until it commits, so publications commit in the
-- order of their numbers and their publication times never decrease along
-- them. src/store.rs explains why.
CREATE TABLE publication_counter (
    one boolean PRIMARY KEY DEFAULT true CHECK (one),
    value bigint NOT NULL CHECK (value >= 0)
);
INSERT INTO publication_counter (value) VALUES (0);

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
    -- The publication's number from publication_counter, the hub's
    -- publication order. A deleted post keeps it. Every list orders by it,
    -- highest first, and the feed tells new posts from old ones by it. The
    -- largest bigint stays unused, so a first page can read below it.
    seq bigint NOT NULL CHECK (seq > 0 AND seq < 9223372036854775807),
    deleted boolean NOT NULL DEFAULT false,
    -- The post envelope exactly as received, and the key id it names.
    envelope bytea,
    signer_key_id bytea CHECK (octet_length(signer_key_id) = 32),
    -- The publication record envelope and the hub media key that signed it.
    record bytea,
    media_key_id bytea REFERENCES media_keys (key_id),
    -- The publication request that asked for the post (section 12.2), as
    -- the first accepted request carried it, enough to verify its
    -- signature again with the hub's audience: the value of its
    -- Whitespace-Signature header (account, key id, time, nonce and
    -- signature), its method, path and raw query, and the BLAKE3 hash and
    -- the bytes of its body. The request's account is the post's account,
    -- and request_key_id is the device key that signed it. A retry never
    -- replaces them. A deletion clears request_body, which holds the post
    -- envelope, and keeps the rest, which holds no content: the signature
    -- still verifies over the stored body hash.
    request_key_id bytea NOT NULL CHECK (octet_length(request_key_id) = 32),
    request_signature bytea NOT NULL,
    request_method text NOT NULL,
    request_path text NOT NULL,
    request_query text NOT NULL,
    request_body_hash bytea NOT NULL CHECK (octet_length(request_body_hash) = 32),
    request_body bytea,
    -- Every number belongs to one post. The check uses a hash index,
    -- which serves equality only, so a page cannot read a range of
    -- numbers across all accounts: its one way to read posts is
    -- posts_by_account_seq, one bounded read per account (src/store.rs).
    CONSTRAINT posts_seq_unique EXCLUDE USING hash (seq WITH =),
    CHECK (deleted = (envelope IS NULL)),
    CHECK (
        (envelope IS NULL) = (signer_key_id IS NULL)
        AND (envelope IS NULL) = (record IS NULL)
        AND (envelope IS NULL) = (media_key_id IS NULL)
        AND (envelope IS NULL) = (request_body IS NULL)
    )
);

-- A creator's posts and the following feed: each account's posts, highest
-- sequence number first.
CREATE INDEX posts_by_account_seq ON posts (account, seq DESC) WHERE NOT deleted;
