-- What the hub records under section 12 of docs/protocol/identity.md.
-- Times are whole seconds since the Unix epoch, read from the hub clock.

-- The hub clock of section 11. One row. Its value is the largest clock
-- reading any transaction has stored. A reading is the larger of the system
-- time and this value, so the clock never goes back.
CREATE TABLE clock (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    value bigint NOT NULL CHECK (value >= 0)
);
INSERT INTO clock (singleton, value) VALUES (true, 0);

-- Every account id the hub ever handed out. Rows are never deleted, so an
-- id is never assigned twice (section 5.1).
CREATE TABLE account_ids (
    account bytea PRIMARY KEY CHECK (octet_length(account) = 16),
    issued_at bigint NOT NULL CHECK (issued_at >= 0)
);

-- An account id handed out for a root key, waiting for the first device
-- certificate. Deleted when the account is created or after it expires.
CREATE TABLE reservations (
    account bytea PRIMARY KEY REFERENCES account_ids (account),
    root_key bytea NOT NULL,
    expires_at bigint NOT NULL CHECK (expires_at >= 0)
);
CREATE INDEX reservations_expires_at ON reservations (expires_at);

-- An account, its current root key, when the hub recorded that key, and
-- the device key whose certificate created the account. A retry of the
-- creation must carry that same certificate. The foreign key to
-- device_keys is added below that table.
CREATE TABLE accounts (
    account bytea PRIMARY KEY REFERENCES account_ids (account),
    root_key bytea NOT NULL,
    recorded_at bigint NOT NULL CHECK (recorded_at >= 0),
    creation_key_id bytea NOT NULL CHECK (octet_length(creation_key_id) = 32)
);

-- A certified device key, with its certificate envelope as received. The
-- key id is the primary key, so a key id names at most one account. Rows
-- are never deleted: a revoked key keeps its row, so it can never be
-- certified again. A transaction that accepts a request, records a
-- revocation or deletes replay records of a key first locks the key's row
-- (SELECT ... FOR NO KEY UPDATE), or inserts it.
CREATE TABLE device_keys (
    key_id bytea PRIMARY KEY CHECK (octet_length(key_id) = 32),
    account bytea NOT NULL REFERENCES accounts (account),
    device_key bytea NOT NULL,
    certificate bytea NOT NULL,
    recorded_at bigint NOT NULL CHECK (recorded_at >= 0)
);
CREATE INDEX device_keys_account ON device_keys (account, recorded_at, key_id);

-- The account and its first device key are inserted in one transaction,
-- each naming the other, so this check waits for the commit.
ALTER TABLE accounts ADD FOREIGN KEY (creation_key_id) REFERENCES device_keys (key_id)
    DEFERRABLE INITIALLY DEFERRED;

-- The revocation or sign-out that revoked a key, as received, and R, the
-- time the hub recorded it (section 9.4). The first one recorded decides R.
CREATE TABLE revocations (
    key_id bytea PRIMARY KEY REFERENCES device_keys (key_id),
    kind text NOT NULL CHECK (kind IN ('device_revocation', 'sign_out')),
    envelope bytea NOT NULL,
    recorded_at bigint NOT NULL CHECK (recorded_at >= 0)
);

-- One row per accepted request (section 11), kept until the hub clock is
-- after expires_at. The first request of a key is the request that enrols
-- it (section 10.8), so its record is inserted with the key's row.
CREATE TABLE replay_records (
    key_id bytea NOT NULL REFERENCES device_keys (key_id),
    nonce bytea NOT NULL CHECK (octet_length(nonce) = 16),
    expires_at bigint NOT NULL CHECK (expires_at >= 0),
    PRIMARY KEY (key_id, nonce)
);
