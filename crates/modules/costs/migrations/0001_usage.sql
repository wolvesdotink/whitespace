-- Usage totals of the costs module. src/store.rs describes how they are
-- written. This runs with search_path set to costs.
--
-- Amounts are whole numbers of their kind's unit: byte-seconds for
-- stored_byte_seconds, bytes for served_bytes, milliseconds for
-- transcode_milliseconds. numeric(39, 0) holds every u128; the CHECK keeps
-- each amount within the u128 range, and the handler stops a sum at its
-- largest value rather than fail.

-- What each account was charged per UTC day. Keyed by the account that
-- keeps a resource, never by one that asked for it. The rows of an account
-- go when the hub deletes it.
CREATE TABLE account_days (
    account bytea NOT NULL CHECK (length(account) = 16),
    day date NOT NULL,
    kind text NOT NULL
        CHECK (kind IN ('stored_byte_seconds', 'served_bytes', 'transcode_milliseconds')),
    amount numeric(39, 0) NOT NULL
        CHECK (amount >= 0 AND amount <= 340282366920938463463374607431768211455),
    PRIMARY KEY (account, day, kind)
);

-- The platform's totals per UTC day. They name no account and stay when
-- an account is deleted.
CREATE TABLE platform_days (
    day date NOT NULL,
    kind text NOT NULL
        CHECK (kind IN ('stored_byte_seconds', 'served_bytes', 'transcode_milliseconds')),
    amount numeric(39, 0) NOT NULL
        CHECK (amount >= 0 AND amount <= 340282366920938463463374607431768211455),
    PRIMARY KEY (day, kind)
);

-- The ids of the usage events already added, so that a redelivered event
-- counts once. An id names no account.
CREATE TABLE applied_events (
    event_id uuid PRIMARY KEY
);
