-- Suspensions of accounts by moderation decisions. One row for the case
-- that decided it. An account is suspended while a row of its has an
-- `ends_at` after the hub clock, so a suspension ends by itself. An ended
-- row stays, for the account's export, until the account's deletion.
CREATE TABLE suspensions (
    account bytea NOT NULL REFERENCES accounts (account),
    case_id bytea NOT NULL UNIQUE CHECK (octet_length(case_id) = 16),
    ends_at bigint NOT NULL CHECK (ends_at >= 0),
    PRIMARY KEY (account, case_id)
);
