-- Who may read what an account publishes: everybody, or with
-- signed_in_only only people who are signed in. The value goes with the
-- account's row when the account is deleted.
ALTER TABLE accounts ADD COLUMN signed_in_only boolean NOT NULL DEFAULT false;

-- The reading pass of each hour, by the hub clock: 32 random bytes that
-- everybody who is signed in gets, whoever asks. A row stays until its pass
-- has ended. The table says nothing about who fetched or used a pass.
CREATE TABLE reading_passes (
    hour bigint PRIMARY KEY CHECK (hour >= 0),
    pass bytea NOT NULL CHECK (octet_length(pass) = 32)
);
