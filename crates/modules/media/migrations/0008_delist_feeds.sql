-- The delist list the hub keeps for each provider it does not run
-- (section 16.2 of docs/protocol/storage.md). A provider has one from the
-- moment it has a row here, which comes before the first grant for it.
-- Rows of both tables stay for good: a provider comes back with the cursor
-- it saved, and an entry never leaves its list. They name no account.
CREATE TABLE delist_feeds (
    provider_id bytea PRIMARY KEY CHECK (octet_length(provider_id) = 32)
);

-- The objects the hub granted to a provider or leased there, delisted or
-- not: what decides which delistings the provider hears of. delist_seq is
-- the entry's sequence number, given once the object is on media.delisted,
-- and never changed after.
CREATE TABLE provider_objects (
    provider_id bytea NOT NULL REFERENCES delist_feeds,
    content_id bytea NOT NULL CHECK (octet_length(content_id) = 33),
    delist_seq bigint CHECK (delist_seq > 0),
    PRIMARY KEY (provider_id, content_id)
);
CREATE UNIQUE INDEX provider_objects_delist_seq ON provider_objects (provider_id, delist_seq)
    WHERE delist_seq IS NOT NULL;
