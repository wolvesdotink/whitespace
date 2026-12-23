-- The SHA-256 of the root key that each change replaced, section 9.6 of
-- docs/protocol/identity.md. The hub refuses it as the root key of any
-- account for as long as it keeps the change, so the index is unique. The
-- table is empty: this version is the first that records changes.
ALTER TABLE root_key_changes
    ADD COLUMN replaced_root_key bytea NOT NULL CHECK (octet_length(replaced_root_key) = 32);
CREATE UNIQUE INDEX root_key_changes_replaced ON root_key_changes (replaced_root_key);
