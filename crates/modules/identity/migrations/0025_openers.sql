-- The openers of a person's account, section 21 of docs/protocol/identity.md:
-- the last list that the root key signed, as received. It is always of the
-- account's current root key, because a change of that key brings the next one.
CREATE TABLE opener_lists (
    account bytea PRIMARY KEY REFERENCES accounts (account),
    envelope bytea NOT NULL
);

-- One row for each entry of the list: the root secret sealed to the opener,
-- which the hub cannot open, and what the hub itself saw. Days count from
-- 1 January 1970, UTC. opener is the hash of its public key, by which a device
-- that signs in asks, so it finds one account.
CREATE TABLE openers (
    opener bytea PRIMARY KEY CHECK (octet_length(opener) = 32),
    account bytea NOT NULL REFERENCES opener_lists (account),
    share bytea NOT NULL CHECK (octet_length(share) = 1727),
    taken_on bigint NOT NULL CHECK (taken_on >= 0),
    taken_by bytea NOT NULL CHECK (octet_length(taken_by) = 32),
    first_opened_on bigint CHECK (first_opened_on >= 0)
);
CREATE INDEX openers_of_account ON openers (account);
