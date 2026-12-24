-- The key that an account's devices seal their backups to, section 11.2 of
-- docs/protocol/messaging.md: the last statement the hub took, as received.
-- It stays when the root key that signed it is replaced: root_key_id then
-- names another key than the account's, and any statement of the new one
-- follows it.
CREATE TABLE backup_keys (
    account bytea PRIMARY KEY REFERENCES accounts (account),
    root_key_id bytea NOT NULL CHECK (octet_length(root_key_id) = 32),
    number bigint NOT NULL CHECK (number > 0),
    envelope bytea NOT NULL
);
