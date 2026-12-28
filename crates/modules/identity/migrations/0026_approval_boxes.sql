-- The boxes through which a device that is signed in lets a new one in,
-- section 22 of docs/protocol/identity.md: the messages in their order, which
-- the hub cannot read. A box that was emptied has none, and keeps its name
-- taken until it expires.
CREATE TABLE approval_boxes (
    name bytea PRIMARY KEY CHECK (octet_length(name) = 32),
    messages bytea[] NOT NULL,
    expires_at bigint NOT NULL
);

CREATE INDEX approval_boxes_expires_at ON approval_boxes (expires_at);
