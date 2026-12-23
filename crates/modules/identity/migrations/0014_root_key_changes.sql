-- Root key changes, section 9.6 of docs/protocol/identity.md.

-- A root key change revokes every device key that it does not list as going
-- on and that has no revocation yet. Such a row names the change by its
-- number and holds no envelope: one change can end thousands of keys, and
-- its envelope has up to 50 KB.
--
-- The new checks are NOT VALID, so adding them does not read the table
-- while it is locked. The old check and NOT NULL held for every row that is
-- in it, so they hold for the new checks too.
--
-- This table comes before the lock on accounts that the foreign key below
-- takes, because a deletion writes the two in that order.
ALTER TABLE revocations
    ADD COLUMN change_number integer,
    ALTER COLUMN envelope DROP NOT NULL,
    DROP CONSTRAINT revocations_kind_check,
    ADD CONSTRAINT revocations_kind_check
        CHECK (kind IN ('device_revocation', 'sign_out', 'root_key_change')) NOT VALID,
    ADD CONSTRAINT revocations_evidence_check
        CHECK ((kind = 'root_key_change') = (change_number IS NOT NULL)
            AND (kind = 'root_key_change') = (envelope IS NULL)) NOT VALID;

-- Every root key change of an account, numbered from 1 in the order the hub
-- recorded them: the envelope as received, its BLAKE3 hash, which the next
-- change names, and when the hub recorded it. Kept until the account is
-- deleted.
CREATE TABLE root_key_changes (
    account bytea NOT NULL REFERENCES accounts (account),
    number integer NOT NULL CHECK (number BETWEEN 1 AND 32),
    envelope bytea NOT NULL,
    hash bytea NOT NULL CHECK (octet_length(hash) = 32),
    recorded_at bigint NOT NULL CHECK (recorded_at >= 0),
    PRIMARY KEY (account, number)
);
