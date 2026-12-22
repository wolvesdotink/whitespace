-- The MLS groups the hub orders, and the queue of each device.

-- One row per group. The state is large, so Postgres keeps it out of the
-- row, and a statement that does not name the column never reads it.
CREATE TABLE messaging.groups (
    group_id BYTEA PRIMARY KEY,
    epoch    BIGINT NOT NULL,
    -- The two accounts of a direct chat. Null for any other group.
    direct   BYTEA[],
    -- ws_mls::HubGroup::to_bytes.
    state    BYTEA NOT NULL,
    CONSTRAINT groups_id_len CHECK (length(group_id) = 32)
);
-- Keys and signatures do not compress.
ALTER TABLE messaging.groups ALTER COLUMN state SET STORAGE EXTERNAL;

-- The devices with a leaf in the state. Each write of the state brings them
-- along.
CREATE TABLE messaging.members (
    group_id      BYTEA NOT NULL REFERENCES messaging.groups ON DELETE CASCADE,
    device_key_id BYTEA NOT NULL,
    account       BYTEA NOT NULL,
    -- The hub dropped an entry of this group that the device did not fetch.
    fell_behind   BOOLEAN NOT NULL DEFAULT FALSE,
    PRIMARY KEY (group_id, device_key_id),
    CONSTRAINT members_device_key_id_len CHECK (length(device_key_id) = 32),
    CONSTRAINT members_account_len CHECK (length(account) = 16)
);
CREATE INDEX members_device ON messaging.members (device_key_id);
CREATE INDEX members_account ON messaging.members (account);

-- One row per device that was ever added to a group.
CREATE TABLE messaging.queues (
    device_key_id BYTEA PRIMARY KEY,
    account       BYTEA NOT NULL,
    last_number   BIGINT NOT NULL DEFAULT 0
);
CREATE INDEX queues_account ON messaging.queues (account);

-- What waits in one queue or more, once. It goes with its last entry.
CREATE TABLE messaging.messages (
    id          BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    group_id    BYTEA NOT NULL,
    kind        TEXT NOT NULL,
    data        BYTEA NOT NULL,
    -- By the hub clock. The transaction that writes the row sets it last.
    received_at BIGINT
);
ALTER TABLE messaging.messages ALTER COLUMN data SET STORAGE EXTERNAL;
CREATE INDEX messages_received ON messaging.messages (received_at);

CREATE TABLE messaging.entries (
    device_key_id BYTEA NOT NULL REFERENCES messaging.queues ON DELETE CASCADE,
    number        BIGINT NOT NULL,
    message_id    BIGINT NOT NULL REFERENCES messaging.messages,
    PRIMARY KEY (device_key_id, number)
);
CREATE INDEX entries_message ON messaging.entries (message_id);
