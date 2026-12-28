-- Orders of authorities for information about a person (article 10 of the
-- Digital Services Act), as an owner of the hub entered them from the
-- authority's mail (docs/decisions/0009-orders-of-authorities.md, section 6).
-- An order names nobody here: only what the hub gave out does.

CREATE TABLE information_orders (
    order_id bytea PRIMARY KEY CHECK (octet_length(order_id) = 16),
    seq bigint GENERATED ALWAYS AS IDENTITY UNIQUE,
    authority text NOT NULL,
    country text NOT NULL CHECK (country ~ '^[A-Z]{2}$'),
    reference text NOT NULL,
    legal_basis text NOT NULL,
    received_at bigint NOT NULL,
    deadline_at bigint CHECK (deadline_at > received_at),
    redress text NOT NULL,
    staff bytea NOT NULL CHECK (octet_length(staff) = 16),
    entered_at bigint NOT NULL,
    -- Until when the authority forbids to tell the person. Nothing ends it by
    -- itself: from then on the alert of deploy/cases.sh asks every day.
    silent_until bigint,
    silence_reference text,
    answered_at bigint,
    answered_by bytea CHECK (octet_length(answered_by) = 16),
    not_an_order boolean NOT NULL DEFAULT false,
    told_at bigint,
    told_by bytea CHECK (octet_length(told_by) = 16),
    UNIQUE (country, reference, received_at),
    CHECK (num_nulls(answered_at, answered_by) IN (0, 2)),
    CHECK (num_nulls(told_at, told_by) IN (0, 2)),
    CHECK (answered_at IS NOT NULL OR told_at IS NULL AND NOT not_an_order),
    CHECK (told_at IS NULL OR NOT not_an_order)
);

-- Which sections of which account's export the command on the server wrote for
-- an order, and when last. The deletion of the account takes it off.
CREATE TABLE information_given (
    order_id bytea NOT NULL REFERENCES information_orders,
    account bytea CHECK (octet_length(account) = 16),
    sections text[] NOT NULL CHECK (sections <> '{}'),
    given_at bigint NOT NULL,
    UNIQUE (order_id, account)
);
CREATE INDEX information_given_by_account ON information_given (account) WHERE account IS NOT NULL;
