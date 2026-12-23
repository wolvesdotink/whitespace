-- Revocations that wait, section 9.7 of docs/protocol/identity.md: a device
-- that is new asked for them. The device key is paused, and counts as revoked
-- from due_at on, whether or not the revocation is in revocations by then.
CREATE TABLE waiting_revocations (
    key_id bytea PRIMARY KEY REFERENCES device_keys (key_id),
    envelope bytea NOT NULL,
    due_at bigint NOT NULL CHECK (due_at >= 0)
);
