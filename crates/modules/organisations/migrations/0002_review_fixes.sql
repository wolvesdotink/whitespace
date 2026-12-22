-- Fixes found by review: move creation keys to their own table, add a
-- cursor index, and add a length check on client_key.

-- A table of its own for creation keys, keyed by (account, client_key),
-- naming the organisation. The organisation's row then holds nothing of
-- its creator. When the account is erased its rows go, and the cascade
-- removes the row when the organisation is deleted.
CREATE TABLE creation_keys (
    account bytea NOT NULL CHECK (octet_length(account) = 16),
    client_key bytea NOT NULL CHECK (octet_length(client_key) = 16),
    organisation bytea NOT NULL REFERENCES organisations (id) ON DELETE CASCADE,
    PRIMARY KEY (account, client_key)
);

-- Migrate existing creation keys: each is the 16-byte account
-- concatenated with the 16-byte client key.
INSERT INTO creation_keys (account, client_key, organisation)
SELECT
    substring(o.creation_key FROM 1 FOR 16),
    substring(o.creation_key FROM 17 FOR 16),
    o.id
FROM organisations o
WHERE octet_length(o.creation_key) = 32;

-- Drop the creation_key column from organisations.
ALTER TABLE organisations DROP COLUMN creation_key;

-- Closing an organisation cascades to creation_keys by organisation.
CREATE INDEX creation_keys_by_organisation ON creation_keys (organisation);

-- The list cursor: memberships of one account by (joined_at DESC,
-- organisation DESC), for a strict total order that never loses rows
-- made in the same instant.
DROP INDEX members_by_account;
CREATE INDEX members_by_account
    ON members (account, joined_at DESC, organisation DESC);
