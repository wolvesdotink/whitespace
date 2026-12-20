-- Staff members, their keys and roles, and the replay state of staff
-- requests (docs/protocol/staff.md). Times are whole seconds since the
-- Unix epoch, read from the staff clock.

-- The replay clock of section 11 of docs/protocol/identity.md, for staff
-- requests. One row. A reading is the larger of the system time and this
-- value, so the clock never goes back.
CREATE TABLE clock (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    value bigint NOT NULL CHECK (value >= 0)
);
INSERT INTO clock (singleton, value) VALUES (true, 0);

-- A staff member. Rows are never deleted: a revoked member keeps the row.
-- A change of a member's standing or roles locks this row (FOR UPDATE),
-- and accepting a request of the member holds a share lock on it, so the
-- two are ordered.
CREATE TABLE members (
    staff bytea PRIMARY KEY CHECK (octet_length(staff) = 16),
    enrolled_at bigint NOT NULL CHECK (enrolled_at >= 0),
    revoked_at bigint CHECK (revoked_at >= 0)
);

CREATE TABLE roles (
    staff bytea NOT NULL REFERENCES members (staff),
    role text NOT NULL CHECK (role IN ('owner', 'moderator', 'operator', 'finance', 'auditor')),
    PRIMARY KEY (staff, role)
);

-- A staff key: an ML-DSA-65 verifying key in the encoding of an account's
-- device key. The key id is the primary key, so a key names at most one
-- member. Rows are never deleted, so a revoked key is never enrolled
-- again. Accepting a request, revoking the key and deleting its replay
-- records first lock the key's row.
CREATE TABLE keys (
    key_id bytea PRIMARY KEY CHECK (octet_length(key_id) = 32),
    staff bytea NOT NULL REFERENCES members (staff),
    verifying_key bytea NOT NULL,
    enrolled_at bigint NOT NULL CHECK (enrolled_at >= 0),
    revoked_at bigint CHECK (revoked_at >= 0)
);
CREATE INDEX keys_staff ON keys (staff);

-- One row per accepted staff request, kept until the clock is after
-- expires_at; the acceptance of the next request of the key deletes it.
CREATE TABLE replay_records (
    key_id bytea NOT NULL REFERENCES keys (key_id),
    nonce bytea NOT NULL CHECK (octet_length(nonce) = 16),
    expires_at bigint NOT NULL CHECK (expires_at >= 0),
    PRIMARY KEY (key_id, nonce)
);
