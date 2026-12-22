-- The module migration system (ws-core) creates the schema before it runs
-- this, but sqlx::test in the crate's own tests runs it directly, so the
-- CREATE is here too.
CREATE SCHEMA IF NOT EXISTS messaging;

-- Each row is one MLS key package a device published for others to fetch.
-- The id is the first 16 bytes of the BLAKE3 hash of the serialized
-- key package, so publishing the same bytes twice is a no-op.
CREATE TABLE messaging.key_packages (
    id          BYTEA NOT NULL,
    account     BYTEA NOT NULL,
    device_key_id BYTEA NOT NULL,
    key_package BYTEA NOT NULL,
    last_resort BOOLEAN NOT NULL DEFAULT FALSE,
    published_at BIGINT NOT NULL,
    expires_at  BIGINT NOT NULL,
    consumed    BOOLEAN NOT NULL DEFAULT FALSE,
    CONSTRAINT key_packages_pk PRIMARY KEY (id),
    CONSTRAINT key_packages_id_len CHECK (length(id) = 16),
    CONSTRAINT key_packages_account_len CHECK (length(account) = 16),
    CONSTRAINT key_packages_device_key_id_len CHECK (length(device_key_id) = 32)
);

-- Fetching: find unconsumed, unexpired packages of a target account,
-- grouped by device, preferring regular over last-resort.
CREATE INDEX key_packages_fetch
    ON messaging.key_packages (account, device_key_id, last_resort)
    WHERE NOT consumed;

-- One unconsumed last-resort per device: a new one replaces the old.
CREATE UNIQUE INDEX key_packages_one_last_resort
    ON messaging.key_packages (device_key_id)
    WHERE last_resort AND NOT consumed;

-- Counting unconsumed regular packages per device.
CREATE INDEX key_packages_device_count
    ON messaging.key_packages (device_key_id)
    WHERE NOT consumed AND NOT last_resort;
