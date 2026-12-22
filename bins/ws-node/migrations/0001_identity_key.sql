-- The node's ML-DSA-65 identity key seed. One row, written at first
-- start. The seed is the whole secret of the key: whoever can read this
-- table can sign as the node.

CREATE TABLE identity_key (
    id boolean PRIMARY KEY DEFAULT true CHECK (id),
    seed bytea NOT NULL CHECK (length(seed) = 32)
);
