-- A root key belongs to at most one account at a time, so the recovery
-- phrase alone says which account it opens (section 6.3 of
-- docs/protocol/identity.md). The index is over the hash, because a root
-- key of 2593 bytes nearly fills an index entry.
CREATE UNIQUE INDEX accounts_root_key ON accounts (sha256(root_key));
