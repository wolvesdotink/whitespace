-- The hub's delist list (section 16 of docs/protocol/storage.md): every
-- content id the hub delisted. The hub issues no grant for one, and every
-- answer that serves a manifest names the objects of it that are on the
-- list. An entry stays: version 1 has no relisting. It names no account,
-- no manifest and no case, and no route lists it.
CREATE TABLE delisted (
    content_id bytea PRIMARY KEY CHECK (octet_length(content_id) = 33)
);
