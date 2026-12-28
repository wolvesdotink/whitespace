-- The backup keys of an account's earlier root keys, sealed for the root key
-- root_key_id, as received: section 21.8 of docs/protocol/identity.md. The hub
-- can open none. A device deletes the row once it sealed every backup anew.
CREATE TABLE earlier_backups (
    account bytea PRIMARY KEY REFERENCES accounts (account),
    root_key_id bytea NOT NULL CHECK (octet_length(root_key_id) = 32),
    sealed bytea NOT NULL
);
