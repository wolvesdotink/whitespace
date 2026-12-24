-- The backups of messages (section 11 of docs/protocol/messaging.md). Times
-- are seconds since the Unix epoch, read from the hub clock.

-- A part of a backup is kept as an attachment is, but belongs to no
-- conversation.
ALTER TABLE attachments ALTER COLUMN group_id DROP NOT NULL;

-- The last index that each device brought. It stays when the device signs out.
CREATE TABLE backups (
    account bytea NOT NULL CHECK (octet_length(account) = 16),
    device_key_id bytea NOT NULL CHECK (octet_length(device_key_id) = 32),
    -- Sealed to the backup key of the account.
    sealed bytea NOT NULL,
    written_at bigint NOT NULL CHECK (written_at >= 0),
    PRIMARY KEY (account, device_key_id)
);

-- The parts that the device named beside its index.
CREATE TABLE backup_parts (
    account bytea NOT NULL,
    device_key_id bytea NOT NULL,
    content_id bytea NOT NULL CHECK (octet_length(content_id) = 33),
    PRIMARY KEY (account, content_id, device_key_id),
    FOREIGN KEY (account, device_key_id) REFERENCES backups ON DELETE CASCADE
);
CREATE INDEX backup_parts_index ON backup_parts (account, device_key_id);
