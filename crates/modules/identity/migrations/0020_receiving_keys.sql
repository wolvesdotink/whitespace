-- Receiving keys, section 20.3 of docs/protocol/identity.md.

-- The receiving key of a device that has not ended, as the device signed it.
CREATE TABLE receiving_keys (
    key_id bytea PRIMARY KEY REFERENCES device_keys (key_id),
    envelope bytea NOT NULL
);
