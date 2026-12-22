-- The storage nodes people connect (docs/decisions/0005-connect-a-node.md).
-- Times are seconds since the Unix epoch, read from the hub clock, except
-- issued_at, which the node's clock gave.

-- One row for each connected provider, which names no account: several
-- accounts may share a node. It goes once no account uploads to the node,
-- no live manifest names it, and every statement up to issued_at is too
-- old to be sent again. Its list in delist_feeds stays.
CREATE TABLE nodes (
    provider_id bytea PRIMARY KEY REFERENCES delist_feeds,
    -- The encoded ML-DSA-65 key whose key id is the provider id.
    identity_key bytea NOT NULL CHECK (octet_length(identity_key) = 1953),
    base_url text NOT NULL CHECK (octet_length(base_url) BETWEEN 1 AND 255),
    -- Of the last connection statement the hub accepted. Only a newer one
    -- changes the row.
    issued_at bigint NOT NULL CHECK (issued_at >= 0),
    -- The name led to an address the hub does not fetch from. Until a
    -- later check passes, nothing may send a viewer or an upload there.
    suspended boolean NOT NULL DEFAULT false,
    answered_at bigint NOT NULL CHECK (answered_at >= 0),
    check_at bigint NOT NULL CHECK (check_at >= 0),
    -- Failed checks since the node last answered.
    failures integer NOT NULL DEFAULT 0 CHECK (failures >= 0)
);
CREATE INDEX nodes_due ON nodes (check_at);

-- What the hub keeps of an account that connected a node or tried to.
CREATE TABLE node_accounts (
    account bytea PRIMARY KEY CHECK (octet_length(account) = 16),
    -- The account's upload target, or NULL for hosted storage.
    provider_id bytea REFERENCES nodes,
    -- When the account last went from hosted storage to a node. It stays
    -- after a disconnect, for the limit on changes.
    connected_at bigint CHECK (connected_at >= 0),
    -- The attempts that count against the daily limit, and the first of
    -- them.
    attempts integer NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    attempts_since bigint NOT NULL DEFAULT 0 CHECK (attempts_since >= 0),
    -- The deadline of the attempt that runs, or 0.
    running_until bigint NOT NULL DEFAULT 0 CHECK (running_until >= 0),
    CHECK (provider_id IS NULL OR connected_at IS NOT NULL)
);
CREATE INDEX node_accounts_by_provider ON node_accounts (provider_id);

-- For the question whether a live manifest names a node.
CREATE INDEX leases_by_provider ON leases (provider_id);
