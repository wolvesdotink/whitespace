-- Account deletion, section 9.5 of docs/protocol/identity.md.
--
-- Deleting an account removes its rows from accounts, device_keys,
-- revocations and replay_records. The comments of migration 0001 that say
-- device_keys rows are never deleted describe the rule before this one: a
-- key's row now goes with its account, and retired_keys keeps the key id.

-- Every account the hub deleted, and when, by the hub clock. The account
-- id also stays in account_ids, so it is never assigned again.
CREATE TABLE deleted_accounts (
    account bytea PRIMARY KEY REFERENCES account_ids (account),
    deleted_at bigint NOT NULL CHECK (deleted_at >= 0)
);

-- The key id of every device key of a deleted account, without the
-- account, so that the key is never certified again (section 6).
CREATE TABLE retired_keys (
    key_id bytea PRIMARY KEY CHECK (octet_length(key_id) = 32)
);

-- When an id was handed out says something about its account, and a
-- deleted account keeps nothing it does not need.
ALTER TABLE account_ids ALTER COLUMN issued_at DROP NOT NULL;
