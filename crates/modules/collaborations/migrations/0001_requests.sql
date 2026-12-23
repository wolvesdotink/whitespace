-- The records of the collaborations module: who may send an account a
-- request, and the requests.

-- One row for each account that chose who may send it requests, or that a
-- request names. requests_from is null while the account has not chosen, and
-- is 0 = everyone, 1 = verified organisations, 2 = accounts it follows,
-- 3 = nobody.
CREATE TABLE sides (
    account bytea PRIMARY KEY CHECK (octet_length(account) = 16),
    requests_from smallint CHECK (requests_from IN (0, 1, 2, 3))
);

-- One row for each request. state is 0 = open, 1 = accepted, 2 = declined,
-- 3 = withdrawn. An open one whose expires_at has passed is expired.
-- client_key is the creation key of the request.
CREATE TABLE requests (
    id bytea PRIMARY KEY CHECK (octet_length(id) = 16),
    sender bytea NOT NULL CHECK (octet_length(sender) = 16),
    recipient bytea NOT NULL CHECK (octet_length(recipient) = 16),
    client_key bytea NOT NULL CHECK (octet_length(client_key) = 16),
    title text NOT NULL,
    brief text NOT NULL,
    state smallint NOT NULL DEFAULT 0 CHECK (state IN (0, 1, 2, 3)),
    sent_at timestamptz NOT NULL DEFAULT now(),
    expires_at timestamptz NOT NULL,
    ended_at timestamptz,
    CHECK (sender <> recipient),
    CHECK ((state = 0) = (ended_at IS NULL)),
    UNIQUE (sender, client_key)
);

-- The two lists, newest first, and the erasure of an account.
CREATE INDEX requests_by_sender ON requests (sender, sent_at DESC, id DESC);
CREATE INDEX requests_by_recipient ON requests (recipient, sent_at DESC, id DESC);
