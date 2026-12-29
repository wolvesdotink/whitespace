-- The email address of an account, the codes that confirm one, and the mails
-- that wait to be sent: section 7 of docs/decisions/0016-sign-in.md.
--
-- Whoever has only the database reads no address: `sealed` opens with a key of
-- the hub that no table holds. It is bound to the id of its row and to the
-- account, so that it opens nowhere else. `search` is the keyed hash by which
-- the hub finds an address again.

CREATE TABLE emails (
    account bytea PRIMARY KEY REFERENCES accounts (account),
    -- That of the code that confirmed it.
    id bytea NOT NULL CHECK (octet_length(id) = 16),
    search bytea NOT NULL CHECK (octet_length(search) = 32),
    sealed bytea NOT NULL,
    confirmed_at bigint NOT NULL,
    -- The notices of the day `noticed_on`, which end at a number.
    noticed_on bigint NOT NULL DEFAULT 0,
    notices integer NOT NULL DEFAULT 0
);
CREATE INDEX emails_by_search ON emails (search);

-- The codes that somebody asked for in the last day. No row holds a code: the
-- hub computes it from a key and `id`. `sealed` goes once the code is used or
-- over, and the rest stays for the limits of the day.
CREATE TABLE email_codes (
    id bytea PRIMARY KEY CHECK (octet_length(id) = 16),
    -- Null for one that nobody signed for: the way back into an account.
    account bytea REFERENCES accounts (account),
    search bytea NOT NULL CHECK (octet_length(search) = 32),
    sealed bytea,
    tries integer NOT NULL DEFAULT 0,
    asked_at bigint NOT NULL,
    -- Whether the mail said that no account has the address.
    unknown boolean NOT NULL DEFAULT false
);
CREATE INDEX email_codes_by_account ON email_codes (account, asked_at);
CREATE INDEX email_codes_by_search ON email_codes (search, asked_at) WHERE account IS NULL;
CREATE INDEX email_codes_by_time ON email_codes (asked_at);

-- The mails that wait. A row goes once the provider took the mail, or at its end.
CREATE TABLE mails (
    -- Names the mail for the mailbox too.
    id bytea PRIMARY KEY CHECK (octet_length(id) = 16),
    kind text NOT NULL,
    -- Null for one to somebody who did not sign in, and for the last one.
    account bytea REFERENCES accounts (account),
    code bytea REFERENCES email_codes (id) ON DELETE CASCADE,
    bound_to bytea NOT NULL,
    sealed bytea NOT NULL,
    -- What the mail tells of.
    happened_at bigint NOT NULL,
    tries integer NOT NULL DEFAULT 0,
    next_try_at bigint NOT NULL,
    ends_at bigint NOT NULL,
    CHECK ((kind = 'code') = (code IS NOT NULL))
);
CREATE INDEX mails_by_account ON mails (account);
CREATE INDEX mails_by_code ON mails (code) WHERE code IS NOT NULL;
CREATE INDEX mails_by_next_try ON mails (next_try_at);

-- What the hub sent on a day, for the ceiling and for the operator.
CREATE TABLE mail_days (
    -- Days since 1 January 1970, UTC.
    day bigint NOT NULL,
    kind text NOT NULL,
    begun integer NOT NULL DEFAULT 0,
    sent integer NOT NULL DEFAULT 0,
    -- Ended before the provider took them.
    dropped integer NOT NULL DEFAULT 0,
    -- Not begun, because the ceiling of the day was reached.
    held_back integer NOT NULL DEFAULT 0,
    PRIMARY KEY (day, kind)
);
