-- What an organisation pays for a part of signed terms: section 6 of
-- docs/decisions/0011-collaborations.md. The payment's row in payments says
-- who gets it. Its transfer waits for the part.
CREATE TABLE parts (
    payment uuid PRIMARY KEY REFERENCES payments (id),
    -- The payer's row in payees, the only place that names the account.
    giver uuid NOT NULL REFERENCES payees (payee),
    -- The request whose terms name the part, and which part it is, the same in
    -- each version of the terms.
    request bytea NOT NULL CHECK (octet_length(request) = 16),
    part bytea NOT NULL CHECK (octet_length(part) = 32),
    -- The commission in the signed terms, in basis points.
    commission_rate smallint NOT NULL CHECK (commission_rate BETWEEN 0 AND 10000),
    -- The checkout session and what the worker has to do with it, as in
    -- support.
    checkout_id text UNIQUE,
    expires_at bigint NOT NULL,
    ended boolean NOT NULL DEFAULT false,
    next_try bigint
);
-- Nobody pays twice for one part: it has one payment that is paid or can be.
CREATE UNIQUE INDEX parts_live ON parts (request, part) WHERE NOT ended;
CREATE INDEX parts_giver ON parts (giver);
CREATE INDEX parts_work ON parts (next_try) WHERE next_try IS NOT NULL;
