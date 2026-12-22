-- What one person gives another. Times are as in 0002_transfers.sql.

-- Whether the charge has to go back, because the hub first saw it after an
-- account of the payment was deleted.
ALTER TABLE payments ADD COLUMN give_back boolean NOT NULL DEFAULT false;
CREATE INDEX payments_payee ON payments (payee);

-- One support payment, beside its row in payments, whose opened_at is also
-- the time of the giver's statement.
CREATE TABLE support (
    payment uuid PRIMARY KEY REFERENCES payments (id),
    -- The giver's row in payees, the only place that names the account.
    giver uuid NOT NULL REFERENCES payees (payee),
    -- Who learns that this person gave, and in which version of the words
    -- they stated that they are an adult.
    visibility text NOT NULL CHECK (visibility IN ('recipient', 'unnamed', 'public')),
    words integer NOT NULL,
    -- The one checkout session whose address the hub answered, or NULL while
    -- it answered none, and until when a person can pay in it.
    checkout_id text UNIQUE,
    expires_at bigint NOT NULL,
    -- Whether the session ended without a payment.
    ended boolean NOT NULL DEFAULT false,
    -- When the worker looks at it next, or NULL while nothing has to end.
    next_try bigint
);
CREATE INDEX support_giver ON support (giver);
CREATE INDEX support_work ON support (next_try) WHERE next_try IS NOT NULL;
