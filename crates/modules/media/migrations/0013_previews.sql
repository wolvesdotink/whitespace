-- The previews of images that live on storage nodes
-- (docs/decisions/0005-connect-a-node.md). Each is an object at the hosted
-- provider, which keeps its bytes while a row here names it. Names no
-- account: several people may have published the same image.
CREATE TABLE previews (
    original bytea PRIMARY KEY CHECK (octet_length(original) = 33),
    content_id bytea NOT NULL CHECK (octet_length(content_id) = 33),
    size bigint NOT NULL CHECK (size > 0 AND size <= 65536),
    -- Until when the row stays without a manifest that needs the original,
    -- in seconds since the Unix epoch by the hub clock, or 0 once a manifest
    -- of the original was deleted.
    waits_until bigint NOT NULL CHECK (waits_until >= 0)
);
-- The hosted provider asks whether a row names an object it would delete.
CREATE INDEX previews_by_content ON previews (content_id);
