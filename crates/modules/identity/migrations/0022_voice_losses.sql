-- Since which day an organisation's voice key is due to be replaced, as the start
-- of the day in UTC: when a device that had a share of it was blocked, or its
-- person lost the role or the account. The row goes when the next voice key enrols, and with the
-- organisation. No foreign key: writing a row would lock the account's row,
-- which comes before the shares in the order of locks.
CREATE TABLE voice_losses (
    organisation bytea PRIMARY KEY,
    since bigint NOT NULL
);

-- Null once the device said that the share did not open, or named another
-- receiving key. The row stays: the device had the key, and the next share is not
-- the first one of this device again.
ALTER TABLE key_shares ALTER COLUMN share DROP NOT NULL;
