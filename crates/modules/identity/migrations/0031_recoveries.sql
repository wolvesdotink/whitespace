-- The ways back by mail that run: section 4 of docs/decisions/0016-sign-in.md.
-- A row goes when the attempt ends, however it ends.

CREATE TABLE recoveries (
    -- One attempt at a time.
    account bytea PRIMARY KEY REFERENCES accounts (account),
    -- The link that stops it is computed from this and a key of the hub that no
    -- table holds.
    id bytea NOT NULL UNIQUE CHECK (octet_length(id) = 16),
    -- The device key that began. It is no key of the account before the last
    -- step.
    key_id bytea NOT NULL UNIQUE CHECK (octet_length(key_id) = 32),
    device_key bytea NOT NULL,
    started_at bigint NOT NULL,
    -- The day of the last reminder that is written: 0, 7 or 13.
    reminded integer NOT NULL DEFAULT 0
);
CREATE INDEX recoveries_by_start ON recoveries (started_at);

-- The attempt that a mail tells of and can stop. Once it ended, the mail tells
-- of nothing any more.
ALTER TABLE mails ADD COLUMN recovery bytea REFERENCES recoveries (id) ON DELETE CASCADE;
CREATE INDEX mails_by_recovery ON mails (recovery) WHERE recovery IS NOT NULL;
