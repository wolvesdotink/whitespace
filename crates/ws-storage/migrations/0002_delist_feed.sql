-- The delist feed, docs/protocol/storage-http.md section 7.1 and
-- docs/protocol/storage.md section 16.3. One row. A missing row means the
-- cursor was lost, and the provider starts again at cursor 0.
CREATE TABLE delist_feed (
    id boolean PRIMARY KEY DEFAULT true CHECK (id),
    -- The cursor to ask the hub with next, a u64 stored as bigint
    -- (value - 2^63), like the times.
    next_cursor bigint NOT NULL,
    -- The provider clock value from which the alert of section 16.3
    -- counts: when the provider last verified a fresh page, or when it
    -- created this row.
    fresh_since bigint NOT NULL
);
