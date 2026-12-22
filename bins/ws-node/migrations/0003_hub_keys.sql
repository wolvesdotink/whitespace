-- The hub's keys, as the node verified them last, so that a node that
-- starts while its hub is away goes on serving.

-- The encoded ML-DSA-87 hub root key, once the node read the one whose key
-- id its operator gave.
ALTER TABLE connected_hub ADD COLUMN root_key bytea CHECK (length(root_key) = 2593);

-- Every hub key certificate that verified, in the order the node learned
-- them. A row is never removed: a certificate that revokes a key counts for
-- good (directory section 6.5). The digest keeps each envelope once, since
-- an envelope is too long for an index.
CREATE TABLE hub_key_certificates (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    envelope bytea NOT NULL,
    digest bytea NOT NULL UNIQUE GENERATED ALWAYS AS (sha256(envelope)) STORED
);
